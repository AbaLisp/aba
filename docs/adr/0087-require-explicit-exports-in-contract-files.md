# Mark Aba module visibility explicitly

Aba declarations are private to their module by default, including declarations in a separate contract file. Use `@public` to make a declaration importable by other Aba modules. Use [`export`](0086-use-one-export-annotation-for-all-destinations.md) to expose a declaration to foreign callers. A declaration can carry both annotations.

If a module has a separate contract file, place all contracts marked `@public` or `export` in that file. Private contracts can live in either file. An Aba-public signature must use types accessible to Aba callers. A foreign-only export follows the signature rules of its requested destinations.

Every non-extern function declared in a contract file requires a matching definition, including a private function with no callers.

A contract file can define custom annotations for use on its contracts. Those definitions follow the same module visibility rules as custom annotations in the implementation file.
