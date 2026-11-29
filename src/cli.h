#pragma once

#include <QStringList>

// Commands that need no display, so scripts and agents can work with notes.
// isCommand() decides before the application object exists, because these
// run offscreen.
namespace Cli {
bool isCommand(const QStringList &arguments);
int run(const QStringList &arguments);
}
