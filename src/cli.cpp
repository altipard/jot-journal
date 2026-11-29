// Command shape follows Hype's src/cli.cpp: plain text by default, --json
// for machines, exit 0 or 1 with errors on stderr.
#include "cli.h"

#include "backend.h"

#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QSaveFile>
#include <QTextStream>
#include <cstdio>

namespace {

const char *Usage = R"(Usage: jot [command] [--dir PATH] [--json]

  jot                     open the window
  jot open [ID]           open the window, optionally at a note
  jot list                list notes, newest first
  jot search WORDS...     list notes containing every word
  jot show ID             print a note
  jot new [TEXT...]       create a note from TEXT, or from stdin
  jot path                print the notes folder
  jot skill install       install the agent skill for Claude Code
  jot help                show this help

Notes are Markdown files in ~/Documents/Notes (or $JOT_DIR, or --dir).
An ID is a note's file name, with or without ".md".
)";

const char *Skill = R"(---
name: jot
description: Read, search, and add the user's quick notes kept by the Jot app. Use when the user mentions their notes, jotting something down, or asks what they noted about something.
---

# Jot notes

Jot keeps each note as a Markdown file in one folder (`jot path` prints it).
The first line with text is the note's title. Use the CLI; every command
takes `--json`, exits 0 on success and 1 on failure with the error on stderr.

- `jot list --json` — all notes, newest first: id, title, modified, path.
- `jot search WORDS... --json` — notes containing every word (any case).
- `jot show ID --json` — one note with its full text.
- `jot new "TEXT"` — a new note (or pipe text on stdin); prints the new id.

Edit an existing note by writing its file directly, atomically (write a
temp file beside it, then rename). The open Jot window picks the change up.
Never delete notes unless the user asks; move them to the trash if they do.
)";

QTextStream &out() {
    static QTextStream stream(stdout);
    return stream;
}

int fail(const QString &message) {
    QTextStream(stderr) << "jot: " << message << "\n";
    return 1;
}

QJsonObject toJson(const Backend &store, const Note &note, bool withText) {
    QJsonObject object{{"id", note.id},
                       {"title", Backend::titleOf(note.text)},
                       {"modified", note.modified.toString(Qt::ISODate)},
                       {"path", store.pathOf(note.id)}};
    if (withText)
        object["text"] = note.text;
    return object;
}

int printList(const Backend &store, const QVector<Note> &notes, bool json) {
    if (json) {
        QJsonArray array;
        for (const auto &note : notes)
            array << toJson(store, note, false);
        out() << QJsonDocument(array).toJson(QJsonDocument::Indented);
        return 0;
    }
    for (const auto &note : notes) {
        const QString title = Backend::titleOf(note.text);
        out() << note.id.chopped(3) << "  " << note.modified.toString("yyyy-MM-dd HH:mm") << "  "
              << (title.isEmpty() ? "(untitled)" : title) << "\n";
    }
    return 0;
}

// Splits off the options every command shares.
struct Parsed {
    QStringList words;
    QString directory;
    bool json = false;
    bool ok = true;
};

Parsed parse(const QStringList &arguments) {
    Parsed parsed;
    for (int i = 1; i < arguments.size(); ++i) {
        const QString &arg = arguments[i];
        if (arg == "--json")
            parsed.json = true;
        else if (arg == "--dir" && i + 1 < arguments.size())
            parsed.directory = arguments[++i];
        else if (arg.startsWith("--dir="))
            parsed.directory = arg.mid(6);
        else if (arg == "--dir")
            parsed.ok = false;
        else
            parsed.words << arg;
    }
    return parsed;
}

}

bool Cli::isCommand(const QStringList &arguments) {
    const auto words = parse(arguments).words;
    return !words.isEmpty() && words.first() != "open";
}

int Cli::run(const QStringList &arguments) {
    Parsed parsed = parse(arguments);
    if (!parsed.ok)
        return fail("--dir needs a path");
    const QString command = parsed.words.value(0);
    const QStringList rest = parsed.words.mid(1);

    if (command == "help" || command == "--help" || command == "-h") {
        out() << Usage;
        return 0;
    }

    if (command == "skill") {
        if (rest.value(0) != "install")
            return fail("usage: jot skill install");
        const QString path = QDir::homePath() + "/.claude/skills/jot/SKILL.md";
        QDir().mkpath(QDir::homePath() + "/.claude/skills/jot");
        QSaveFile file(path);
        if (!file.open(QIODevice::WriteOnly) || file.write(Skill) < 0 || !file.commit())
            return fail(QString("couldn't write %1: %2").arg(path, file.errorString()));
        if (parsed.json)
            out() << QJsonDocument(QJsonObject{{"installed", path}}).toJson(QJsonDocument::Compact) << "\n";
        else
            out() << "Installed " << path << "\n";
        return 0;
    }

    Backend store(parsed.directory, false);
    if (!store.error().isEmpty())
        return fail(store.error());

    if (command == "path") {
        if (parsed.json)
            out() << QJsonDocument(QJsonObject{{"path", store.directory()}}).toJson(QJsonDocument::Compact) << "\n";
        else
            out() << store.directory() << "\n";
        return 0;
    }

    if (command == "list")
        return printList(store, store.all(), parsed.json);

    if (command == "search") {
        if (rest.isEmpty())
            return fail("usage: jot search WORDS...");
        return printList(store, store.matching(rest.join(' ')), parsed.json);
    }

    if (command == "show") {
        const QString id = store.resolve(rest.value(0));
        if (rest.size() != 1 || id.isEmpty())
            return fail(rest.isEmpty() ? "usage: jot show ID" : QString("no note %1").arg(rest.value(0)));
        for (const auto &note : store.all())
            if (note.id == id) {
                if (parsed.json)
                    out() << QJsonDocument(toJson(store, note, true)).toJson(QJsonDocument::Indented);
                else
                    out() << note.text << (note.text.endsWith('\n') ? "" : "\n");
                return 0;
            }
        return fail(QString("no note %1").arg(id));
    }

    if (command == "new") {
        QString text = rest.join(' ');
        if (rest.isEmpty()) {
            QFile input;
            if (!input.open(stdin, QIODevice::ReadOnly))
                return fail("couldn't read stdin");
            text = QString::fromUtf8(input.readAll());
        }
        if (text.trimmed().isEmpty())
            return fail("the note is empty");
        if (!text.endsWith('\n'))
            text += '\n';
        const QString id = store.newNote(text);
        if (id.isEmpty())
            return fail(store.error());
        const Note note{id, text, QFileInfo(store.pathOf(id)).lastModified()};
        if (parsed.json)
            out() << QJsonDocument(toJson(store, note, false)).toJson(QJsonDocument::Compact) << "\n";
        else
            out() << id.chopped(3) << "\n";
        return 0;
    }

    out().flush();
    QTextStream(stderr) << "jot: unknown command " << command << "\n\n" << Usage;
    return 1;
}
