# Save lockfiles when the script calls gen-lock?

`(gen-lock? true)` saves the resolved lockfile when the call is reached while running source through Aba. Checking or building a script does not execute the call. A standalone executable reports that the source build's lockfile is unavailable to save.
