# Import definitions without running top-level actions

An import makes a file's definitions available without running its top-level actions. Run the file directly or call an exported function explicitly to perform those actions. This lets a script expose helpers without triggering unrelated work when another script imports them.
