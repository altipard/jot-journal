#pragma once

#include <QDateTime>
#include <QFileSystemWatcher>
#include <QObject>
#include <QTimer>
#include <QVariantList>
#include <QVector>

// One note is one Markdown file in the notes folder. Its file name is its id,
// so the folder stays readable and editable by any other tool.
struct Note {
    QString id;
    QString text;
    QDateTime modified;
};

// The notes folder and the note being edited. Typing goes through setText(),
// which saves atomically after a short pause; anything that changes the
// folder from outside (another editor, `jot new`, sync) is picked up by a
// watcher and shown without a restart.
class Backend : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString directory READ directory CONSTANT)
    Q_PROPERTY(QVariantList notes READ notes NOTIFY notesChanged)
    Q_PROPERTY(int totalCount READ totalCount NOTIFY notesChanged)
    Q_PROPERTY(QString filter READ filter WRITE setFilter NOTIFY filterChanged)
    Q_PROPERTY(QString currentId READ currentId NOTIFY currentChanged)
    Q_PROPERTY(QString currentTitle READ currentTitle NOTIFY currentTitleChanged)
    Q_PROPERTY(bool dirty READ dirty NOTIFY dirtyChanged)
    Q_PROPERTY(QString error READ error NOTIFY errorChanged)

public:
    explicit Backend(const QString &directory = {}, bool watch = true, QObject *parent = nullptr);
    ~Backend() override;

    static QString defaultDirectory();
    static QString titleOf(const QString &text);
    static QString previewOf(const QString &text);
    static bool isValidId(const QString &id);

    QString directory() const { return m_directory; }
    QString pathOf(const QString &id) const;
    QVariantList notes() const;
    int totalCount() const { return int(m_notes.size()); }
    QString filter() const { return m_filter; }
    void setFilter(const QString &filter);
    QString currentId() const { return m_currentId; }
    QString currentTitle() const { return titleOf(m_currentText); }
    Q_INVOKABLE QString currentText() const { return m_currentText; }
    bool dirty() const { return m_dirty; }
    QString error() const { return m_error; }

    const QVector<Note> &all() const { return m_notes; }
    QVector<Note> matching(const QString &query) const;
    // Accepts an id with or without ".md"; returns the id, or an empty string.
    QString resolve(const QString &idOrName) const;

    // Opens the newest note, or starts one when the folder is empty.
    Q_INVOKABLE void start();
    Q_INVOKABLE QString newNote(const QString &text = {});
    Q_INVOKABLE bool open(const QString &id);
    Q_INVOKABLE void openRelative(int delta);
    Q_INVOKABLE void openFirstMatch();
    Q_INVOKABLE void setText(const QString &text);
    Q_INVOKABLE bool save();
    Q_INVOKABLE bool removeCurrent();
    // Saves pending typing and drops the current note if it was left empty.
    Q_INVOKABLE void close();
    void rescan();

signals:
    void notesChanged();
    void filterChanged();
    void currentChanged();
    void currentTitleChanged();
    void dirtyChanged();
    void errorChanged();
    // The editor's text must be replaced: a note was opened, or the open
    // note changed on disk while it had no unsaved typing.
    void textLoaded(const QString &text);

private:
    bool writeFile(const QString &id, const QString &text);
    QString uniqueId() const;
    void setCurrent(const QString &id, const QString &text);
    void setDirty(bool dirty);
    void setError(const QString &error);
    void sortNotes();
    void rearmWatcher();
    int indexOf(const QString &id) const;

    QString m_directory;
    QVector<Note> m_notes;
    QString m_filter;
    QString m_currentId;
    QString m_currentText;
    bool m_dirty = false;
    QString m_error;
    bool m_watch;
    QFileSystemWatcher m_watcher;
    QTimer m_saveTimer;
    QTimer m_rescanTimer;
};
