#include "backend.h"

#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QRegularExpression>
#include <QSaveFile>
#include <algorithm>

namespace {
// Notes are meant to be short; a huge file dropped into the folder is listed
// by its beginning rather than read whole on every rescan.
constexpr qint64 MaxRead = 1024 * 1024;

bool readText(const QString &path, QString *text, QDateTime *modified) {
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly))
        return false;
    *text = QString::fromUtf8(file.read(MaxRead));
    *modified = QFileInfo(path).lastModified();
    return true;
}
}

Backend::Backend(const QString &directory, bool watch, QObject *parent)
    : QObject(parent), m_directory(directory.isEmpty() ? defaultDirectory() : directory), m_watch(watch) {
    m_directory = QDir::cleanPath(QDir(m_directory).absolutePath());
    if (!QDir().mkpath(m_directory))
        setError(tr("Can't create the notes folder %1").arg(m_directory));

    m_saveTimer.setSingleShot(true);
    m_saveTimer.setInterval(500);
    connect(&m_saveTimer, &QTimer::timeout, this, &Backend::save);

    m_rescanTimer.setSingleShot(true);
    m_rescanTimer.setInterval(150);
    connect(&m_rescanTimer, &QTimer::timeout, this, &Backend::rescan);
    connect(&m_watcher, &QFileSystemWatcher::directoryChanged, this, [this] { m_rescanTimer.start(); });
    connect(&m_watcher, &QFileSystemWatcher::fileChanged, this, [this] { m_rescanTimer.start(); });

    rescan();
}

Backend::~Backend() {
    close();
}

QString Backend::defaultDirectory() {
    const QString overridden = qEnvironmentVariable("JOT_DIR");
    return overridden.isEmpty() ? QDir::homePath() + "/Documents/Notes" : overridden;
}

// The first line with any text, without Markdown heading marks.
QString Backend::titleOf(const QString &text) {
    static const QRegularExpression heading(R"(^\s*#+\s*)");
    for (const auto &line : text.split('\n')) {
        QString title = line.trimmed();
        title.remove(heading);
        if (!title.isEmpty())
            return title.left(120);
    }
    return {};
}

// The text after the title, flattened onto one line for the sidebar.
QString Backend::previewOf(const QString &text) {
    const auto lines = text.split('\n');
    bool pastTitle = false;
    QStringList rest;
    for (const auto &line : lines) {
        const QString trimmed = line.trimmed();
        if (trimmed.isEmpty())
            continue;
        if (!pastTitle) {
            pastTitle = true;
            continue;
        }
        rest << trimmed;
        if (rest.join(' ').size() > 160)
            break;
    }
    return rest.join(' ').left(160);
}

// Ids are plain file names, so nothing can reach outside the notes folder.
bool Backend::isValidId(const QString &id) {
    return id.endsWith(".md") && id.size() > 3 && !id.contains('/') && !id.startsWith('.');
}

QString Backend::pathOf(const QString &id) const {
    return m_directory + "/" + id;
}

QString Backend::resolve(const QString &idOrName) const {
    QString id = QFileInfo(idOrName).fileName();
    if (!id.endsWith(".md"))
        id += ".md";
    return isValidId(id) && QFileInfo::exists(pathOf(id)) ? id : QString();
}

QVariantList Backend::notes() const {
    QVariantList list;
    for (const auto &note : matching(m_filter))
        list << QVariantMap{{"id", note.id},
                            {"title", titleOf(note.text)},
                            {"preview", previewOf(note.text)},
                            {"modified", note.modified}};
    return list;
}

// Every word of the query must appear somewhere in the note, in any case.
QVector<Note> Backend::matching(const QString &query) const {
    const auto words = query.split(' ', Qt::SkipEmptyParts);
    if (words.isEmpty())
        return m_notes;
    QVector<Note> result;
    for (const auto &note : m_notes) {
        const bool all = std::all_of(words.begin(), words.end(), [&](const QString &word) {
            return note.text.contains(word, Qt::CaseInsensitive);
        });
        if (all)
            result << note;
    }
    return result;
}

void Backend::setFilter(const QString &filter) {
    if (filter == m_filter)
        return;
    m_filter = filter;
    emit filterChanged();
    emit notesChanged();
}

void Backend::start() {
    if (!m_currentId.isEmpty())
        return;
    if (m_notes.isEmpty())
        newNote();
    else
        open(m_notes.first().id);
}

QString Backend::uniqueId() const {
    const QString stem = QDateTime::currentDateTime().toString("yyyy-MM-dd-HHmmss");
    QString id = stem + ".md";
    for (int n = 2; QFileInfo::exists(pathOf(id)); ++n)
        id = QString("%1-%2.md").arg(stem).arg(n);
    return id;
}

QString Backend::newNote(const QString &text) {
    close();
    const QString id = uniqueId();
    if (!writeFile(id, text))
        return {};
    m_notes.prepend({id, text, QFileInfo(pathOf(id)).lastModified()});
    sortNotes();
    setCurrent(id, text);
    emit notesChanged();
    rearmWatcher();
    return id;
}

bool Backend::open(const QString &id) {
    if (id == m_currentId)
        return true;
    if (!isValidId(id))
        return false;
    close();
    QString text;
    QDateTime modified;
    if (!readText(pathOf(id), &text, &modified)) {
        setError(tr("Couldn't read %1").arg(pathOf(id)));
        return false;
    }
    setCurrent(id, text);
    return true;
}

void Backend::openRelative(int delta) {
    const auto list = matching(m_filter);
    if (list.isEmpty())
        return;
    int index = -1;
    for (int i = 0; i < list.size(); ++i)
        if (list[i].id == m_currentId)
            index = i;
    index = index < 0 ? 0 : std::clamp(index + delta, 0, int(list.size()) - 1);
    open(list[index].id);
}

void Backend::openFirstMatch() {
    const auto list = matching(m_filter);
    if (!list.isEmpty())
        open(list.first().id);
}

void Backend::setText(const QString &text) {
    if (m_currentId.isEmpty() || text == m_currentText)
        return;
    const QString oldTitle = titleOf(m_currentText);
    m_currentText = text;
    if (titleOf(text) != oldTitle)
        emit currentTitleChanged();
    setDirty(true);
    m_saveTimer.start();
}

bool Backend::save() {
    m_saveTimer.stop();
    if (!m_dirty || m_currentId.isEmpty())
        return true;
    if (!writeFile(m_currentId, m_currentText))
        return false;
    setDirty(false);

    const int index = indexOf(m_currentId);
    const QDateTime modified = QFileInfo(pathOf(m_currentId)).lastModified();
    if (index >= 0) {
        m_notes[index].text = m_currentText;
        m_notes[index].modified = modified;
    } else {
        m_notes << Note{m_currentId, m_currentText, modified};
    }
    sortNotes();
    emit notesChanged();
    rearmWatcher();
    return true;
}

// Writes beside the target and renames over it, so a crash mid-save never
// leaves a half-written note.
bool Backend::writeFile(const QString &id, const QString &text) {
    QSaveFile file(pathOf(id));
    if (!file.open(QIODevice::WriteOnly) || file.write(text.toUtf8()) < 0 || !file.commit()) {
        setError(tr("Couldn't save %1: %2").arg(pathOf(id), file.errorString()));
        return false;
    }
    setError({});
    return true;
}

// Deleted notes go to the trash rather than disappearing, so a slip of the
// keyboard can always be undone from the file manager.
bool Backend::removeCurrent() {
    if (m_currentId.isEmpty())
        return false;
    m_saveTimer.stop();
    const QString id = m_currentId;
    if (QFileInfo::exists(pathOf(id)) && !QFile::moveToTrash(pathOf(id))) {
        setError(tr("Couldn't move %1 to the trash").arg(pathOf(id)));
        return false;
    }
    const auto list = matching(m_filter);
    QString next;
    for (int i = 0; i < list.size(); ++i)
        if (list[i].id == id)
            next = i + 1 < list.size() ? list[i + 1].id : i > 0 ? list[i - 1].id : QString();
    m_notes.removeAt(indexOf(id));
    setDirty(false);
    m_currentId.clear();
    m_currentText.clear();
    emit notesChanged();
    if (!next.isEmpty())
        open(next);
    else if (!m_notes.isEmpty())
        open(m_notes.first().id);
    else
        newNote();
    return true;
}

void Backend::close() {
    if (m_currentId.isEmpty())
        return;
    save();
    // A note left empty holds nothing worth keeping; dropping it stops
    // "new note, then changed my mind" from littering the folder.
    if (!m_dirty && m_currentText.trimmed().isEmpty()) {
        QFile::remove(pathOf(m_currentId));
        const int index = indexOf(m_currentId);
        if (index >= 0) {
            m_notes.removeAt(index);
            emit notesChanged();
        }
    }
}

void Backend::rescan() {
    QVector<Note> found;
    const auto names = QDir(m_directory).entryList({"*.md"}, QDir::Files);
    for (const auto &name : names) {
        if (!isValidId(name))
            continue;
        Note note{name, {}, {}};
        if (readText(pathOf(name), &note.text, &note.modified))
            found << note;
    }
    // Unsaved typing in the open note wins over what's on disk; it is
    // written out at the next pause anyway.
    if (m_dirty) {
        bool present = false;
        for (auto &note : found)
            if (note.id == m_currentId) {
                note.text = m_currentText;
                present = true;
            }
        if (!present)
            found << Note{m_currentId, m_currentText, QDateTime::currentDateTime()};
    }

    auto same = [](const QVector<Note> &a, const QVector<Note> &b) {
        if (a.size() != b.size())
            return false;
        for (int i = 0; i < a.size(); ++i)
            if (a[i].id != b[i].id || a[i].text != b[i].text || a[i].modified != b[i].modified)
                return false;
        return true;
    };
    std::swap(m_notes, found);
    sortNotes();
    const bool changed = !same(m_notes, found);
    rearmWatcher();
    if (changed)
        emit notesChanged();

    if (m_currentId.isEmpty() || m_dirty)
        return;
    const int index = indexOf(m_currentId);
    if (index < 0) {
        // Removed from outside while open: move on to what's left.
        m_currentId.clear();
        m_currentText.clear();
        emit currentChanged();
        if (!m_notes.isEmpty())
            open(m_notes.first().id);
    } else if (m_notes[index].text != m_currentText) {
        const QString oldTitle = titleOf(m_currentText);
        m_currentText = m_notes[index].text;
        if (titleOf(m_currentText) != oldTitle)
            emit currentTitleChanged();
        emit textLoaded(m_currentText);
    }
}

void Backend::setCurrent(const QString &id, const QString &text) {
    m_currentId = id;
    m_currentText = text;
    setDirty(false);
    emit currentChanged();
    emit currentTitleChanged();
    emit textLoaded(text);
}

void Backend::setDirty(bool dirty) {
    if (dirty == m_dirty)
        return;
    m_dirty = dirty;
    emit dirtyChanged();
}

void Backend::setError(const QString &error) {
    if (error == m_error)
        return;
    m_error = error;
    emit errorChanged();
}

void Backend::sortNotes() {
    std::sort(m_notes.begin(), m_notes.end(), [](const Note &a, const Note &b) {
        return a.modified != b.modified ? a.modified > b.modified : a.id > b.id;
    });
}

// Saves replace files by renaming, which drops them from the watch, so the
// watch is re-armed after every change.
void Backend::rearmWatcher() {
    if (!m_watch)
        return;
    const auto paths = m_watcher.files() + m_watcher.directories();
    if (!paths.isEmpty())
        m_watcher.removePaths(paths);
    QStringList wanted{m_directory};
    for (const auto &note : m_notes)
        if (QFileInfo::exists(pathOf(note.id)))
            wanted << pathOf(note.id);
    if (QFileInfo::exists(m_directory))
        m_watcher.addPaths(wanted);
}

int Backend::indexOf(const QString &id) const {
    for (int i = 0; i < m_notes.size(); ++i)
        if (m_notes[i].id == id)
            return i;
    return -1;
}
