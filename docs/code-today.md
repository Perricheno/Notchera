# Code today

On Windows, the closed island shows what you did in your Git projects today: commits, pushes, pulls, and lines added and removed. The counter rests at the island's right end beside the clock, the music and the marks of [who is working](ai-usage.md#who-is-working-now); it is shorter where room is needed, and away while everything is zero. Each commit, push and pull also gets a picture of its own for about two and a half seconds. They wait for each other, so none is lost; only when more than four wait do two of one kind from one project become one.

Settings, **Code today**, has a switch for the counter, a switch for the pictures, and the list of projects. With both switches off nothing is read.

- **Projects:** the ones where Claude Code or Codex worked in the last seven days are found from the folders named in their logs. **Add folder…** adds any other (a folder with several projects adds each of them), **Remove** takes one off for good, until you add it again. At most 24 are followed; projects in the temporary folder are not found by themselves.
- **Reads:** the journals Git keeps of each branch (`.git/logs`), so commits from any program count, and Git needn't be installed. Lines come from your own `git.exe`: without it there are none. It is run hidden, at low priority and with a time limit, told not to lock or write anything, not to go online, and not to start the project's hooks or filters.
- **Changes nothing.** No file in a project is written, and no path, commit message, email or line of code goes into Notchera's log or off the PC. `code-today.json` in Notchera's cache folder keeps the day's numbers and one-way hashes, so they stay after a restart.
- **Your own commits only.** A commit counts when its author is the one Git would use in that project. Someone else's commit that you apply shows its picture but isn't counted.
- **Commits:** amending doesn't count twice, a rebase makes no new ones, and a commit you take back is taken off again. **Pushes** and **pulls** are counted as times; the picture says how many commits. Fetching alone is not a pull.
- **Lines** are those of the day's commits, plus what isn't committed yet in files changed today. Binary files and files Git ignores are left out.
- **The day** starts at midnight, local time.

**What it costs:** nothing runs on a timer. Windows says when a file in a project changes; a commit is looked at within half a second, other changes only once it has been quiet for three seconds (twenty at most). The lines not committed yet are then counted at idle priority, at least ten seconds apart, and never for more than a fiftieth of the processor's time, so a very big project is counted more rarely. While the PC is locked, the screen is off or battery saver is on, they aren't counted at all.

**Not seen:** pushing only tags, pushing to an address without a named remote, projects that keep their branches in Git's newer `reftable` format, projects in WSL. When your whole home folder or a whole drive is one Git project, its uncommitted lines are only counted anew after a commit, push or pull.
