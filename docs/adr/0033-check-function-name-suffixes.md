# Check function name suffixes

A function whose contract permits it to mutate an argument must have a name ending in `!`. A name ending in `?` must return `bool`. A boolean return does not require a `?`, so a function that changes an argument and reports success can use the `!` suffix.
