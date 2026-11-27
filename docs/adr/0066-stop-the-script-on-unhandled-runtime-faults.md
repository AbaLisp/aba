# Stop the script on unhandled runtime faults

An unhandled runtime fault stops the script with a nonzero exit status. Aba reports the source location responsible when available. Normal recoverable library failures can be handled through `Result`.
