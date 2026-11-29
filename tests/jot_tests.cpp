#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QtTest>

#include "backend.h"
#include "theme.h"
#include "translator.h"

class JotTests : public QObject {
    Q_OBJECT

private slots:
    void titlesAndPreviews()
    {
        QCOMPARE(Backend::titleOf("\n\n# Groceries\nmilk\n\neggs"), QString("Groceries"));
        QCOMPARE(Backend::titleOf("   \n"), QString());
        QCOMPARE(Backend::previewOf("# Groceries\nmilk\n\neggs"), QString("milk eggs"));
        QVERIFY(Backend::isValidId("a.md"));
        QVERIFY(!Backend::isValidId("../a.md"));
        QVERIFY(!Backend::isValidId(".hidden.md"));
        QVERIFY(!Backend::isValidId("a.txt"));
    }

    void createsTheFolder()
    {
        QTemporaryDir dir;
        Backend backend(dir.path() + "/deep/notes", false);
        QVERIFY(QFileInfo(dir.path() + "/deep/notes").isDir());
        QVERIFY(backend.error().isEmpty());
    }

    void typingSavesAfterAPause()
    {
        QTemporaryDir dir;
        Backend backend(dir.path(), false);
        const QString id = backend.newNote();
        QVERIFY(QFile::exists(dir.path() + "/" + id));
        backend.setText("# Hello\nworld");
        QVERIFY(backend.dirty());
        QCOMPARE(backend.currentTitle(), QString("Hello"));
        QTRY_VERIFY(!backend.dirty());
        QCOMPARE(read(dir.path() + "/" + id), QByteArray("# Hello\nworld"));
    }

    void emptyNotesAreDroppedWhenLeft()
    {
        QTemporaryDir dir;
        Backend backend(dir.path(), false);
        const QString first = backend.newNote("Keep me\n");
        const QString empty = backend.newNote();
        QVERIFY(QFile::exists(dir.path() + "/" + empty));
        QVERIFY(backend.open(first));
        QVERIFY(!QFile::exists(dir.path() + "/" + empty));
        QCOMPARE(backend.totalCount(), 1);
    }

    void closingFlushesPendingTyping()
    {
        QTemporaryDir dir;
        QString id;
        {
            Backend backend(dir.path(), false);
            id = backend.newNote();
            backend.setText("unsaved");
        }
        QCOMPARE(read(dir.path() + "/" + id), QByteArray("unsaved"));
    }

    void filterMatchesEveryWord()
    {
        QTemporaryDir dir;
        write(dir.path() + "/a.md", "Groceries\nMilk and eggs");
        write(dir.path() + "/b.md", "Ideas\nmilkshake bar");
        write(dir.path() + "/c.md", "Meeting");
        Backend backend(dir.path(), false);
        QCOMPARE(backend.totalCount(), 3);
        backend.setFilter("milk");
        QCOMPARE(backend.notes().size(), 2);
        backend.setFilter("MILK eggs");
        QCOMPARE(backend.notes().size(), 1);
        QCOMPARE(backend.notes().first().toMap().value("title").toString(), QString("Groceries"));
        backend.openFirstMatch();
        QCOMPARE(backend.currentId(), QString("a.md"));
    }

    void startOpensTheNewestNote()
    {
        QTemporaryDir dir;
        write(dir.path() + "/old.md", "Old");
        QFile old(dir.path() + "/old.md");
        QVERIFY(old.open(QIODevice::ReadWrite));
        QVERIFY(old.setFileTime(QDateTime::currentDateTime().addDays(-1), QFileDevice::FileModificationTime));
        old.close();
        write(dir.path() + "/new.md", "New");
        Backend backend(dir.path(), false);
        backend.start();
        QCOMPARE(backend.currentId(), QString("new.md"));
        backend.openRelative(1);
        QCOMPARE(backend.currentId(), QString("old.md"));
        backend.openRelative(1);
        QCOMPARE(backend.currentId(), QString("old.md"));
    }

    void startWithNoNotesBeginsOne()
    {
        QTemporaryDir dir;
        Backend backend(dir.path(), false);
        backend.start();
        QVERIFY(!backend.currentId().isEmpty());
    }

    void outsideChangesReloadTheOpenNote()
    {
        QTemporaryDir dir;
        write(dir.path() + "/a.md", "Before");
        Backend backend(dir.path());
        QSignalSpy loaded(&backend, &Backend::textLoaded);
        backend.start();
        QCOMPARE(loaded.count(), 1);
        write(dir.path() + "/a.md", "After");
        QTRY_COMPARE(backend.currentText(), QString("After"));
        QCOMPARE(loaded.last().first().toString(), QString("After"));
        write(dir.path() + "/b.md", "Another");
        QTRY_COMPARE(backend.totalCount(), 2);
    }

    void unsavedTypingWinsOverDisk()
    {
        QTemporaryDir dir;
        write(dir.path() + "/a.md", "Before");
        Backend backend(dir.path(), false);
        backend.start();
        backend.setText("Mine");
        write(dir.path() + "/a.md", "Theirs");
        backend.rescan();
        QCOMPARE(backend.currentText(), QString("Mine"));
    }

    void resolveStaysInsideTheFolder()
    {
        QTemporaryDir dir;
        write(dir.path() + "/a.md", "A");
        Backend backend(dir.path(), false);
        QCOMPARE(backend.resolve("a"), QString("a.md"));
        QCOMPARE(backend.resolve("a.md"), QString("a.md"));
        QCOMPARE(backend.resolve("missing"), QString());
    }

    void themeFallsBack()
    {
        QTemporaryDir dir;
        Theme theme(dir.path());
        QCOMPARE(theme.accent(), QString("#FFD60A"));
        QCOMPARE(theme.accentForeground(), QString("black"));
    }

    void themeReadsAccent()
    {
        QTemporaryDir dir;
        QDir(dir.path()).mkpath("theme");
        QFile colors(dir.path() + "/theme/colors.toml");
        QVERIFY(colors.open(QIODevice::WriteOnly));
        colors.write("accent = \"#112233\"\n");
        colors.close();

        Theme theme(dir.path());
        QCOMPARE(theme.accent(), QString("#112233"));
        QCOMPARE(theme.accentForeground(), QString("white"));
    }

    void themeFollowsHyprlandRounding()
    {
        QTemporaryDir dir;
        const QString response = dir.filePath("response.json"), command = dir.filePath("hyprctl");
        auto write = [](const QString &path, const QByteArray &data) {
            QFile file(path);
            return file.open(QIODevice::WriteOnly) && file.write(data) == data.size();
        };
        QVERIFY(write(command, "#!/bin/sh\ncat '" + response.toUtf8() + "'\n"));
        QVERIFY(QFile::setPermissions(command, QFile::ReadOwner | QFile::WriteOwner | QFile::ExeOwner));
        QVERIFY(write(response, "{\"int\":0}"));

        Theme theme(dir.path(), nullptr, command);
        QCOMPARE(theme.radius(), 0);
        QVERIFY(write(response, "{\"int\":6}"));
        QTRY_COMPARE(theme.radius(), 6);
    }

    void translatorFallsBackToEnglish()
    {
        QTemporaryDir dir;
        Translator translator(dir.path() + "/language", dir.path());
        QCOMPARE(translator.language(), QString("en"));
        QVERIFY(translator.translate("Main", "Save").isNull());
    }

    void translatorFollowsTheLanguageFile()
    {
        QTemporaryDir dir;
        write(dir.path() + "/language", "pt-BR\n");
        write(dir.path() + "/pt.json", R"({"Save": "Guardar", "Open": "Abrir"})");
        write(dir.path() + "/pt-BR.json", R"({"Save": "Salvar"})");

        Translator translator(dir.path() + "/language", dir.path());
        QCOMPARE(translator.language(), QString("pt-BR"));
        QCOMPARE(translator.translate("Main", "Save"), QString("Salvar"));
        QCOMPARE(translator.translate("Main", "Open"), QString("Abrir"));
        QVERIFY(translator.translate("Main", "Quit").isNull());
    }

    void translatorPicksPluralForms()
    {
        QTemporaryDir dir;
        write(dir.path() + "/language", "ru\n");
        write(dir.path() + "/en.json", R"({"%n clips": {"one": "%n clip", "other": "%n clips"}})");
        write(dir.path() + "/ru.json", R"({"%n clips": {"one": "%n клип", "few": "%n клипа", "many": "%n клипов", "other": "%n клипа"}})");

        Translator translator(dir.path() + "/language", dir.path());
        QCOMPARE(translator.translate("Main", "%n clips", nullptr, 21), QString("%n клип"));
        QCOMPARE(translator.translate("Main", "%n clips", nullptr, 22), QString("%n клипа"));
        QCOMPARE(translator.translate("Main", "%n clips", nullptr, 25), QString("%n клипов"));
        QCOMPARE(Translator::pluralCategory("ar", 11), QString("many"));
        QCOMPARE(Translator::pluralCategory("ja", 1), QString("other"));
    }

private:
    static QByteArray read(const QString &path)
    {
        QFile file(path);
        return file.open(QIODevice::ReadOnly) ? file.readAll() : QByteArray();
    }

    static void write(const QString &path, const QByteArray &contents)
    {
        QFile file(path);
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.write(contents);
    }
};

QTEST_MAIN(JotTests)
#include "jot_tests.moc"
