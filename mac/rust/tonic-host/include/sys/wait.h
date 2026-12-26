// SPDX-License-Identifier: GPL-3.0-or-later
// Windows has no child processes of this kind: waiting reports none.
#pragma once
#include <signal.h>
#include <unistd.h>
#define WIFSIGNALED(s) (((s) & 0x7f) != 0 && ((s) & 0x7f) != 0x7f)
#define WTERMSIG(s) ((s) & 0x7f)
#define WEXITSTATUS(s) (((s) >> 8) & 0xff)
#define WIFEXITED(s) (((s) & 0x7f) == 0)
#define WNOHANG 1
extern "C" {
int waitpid(int pid, int* status, int options);
int kill(int pid, int signal);
}
