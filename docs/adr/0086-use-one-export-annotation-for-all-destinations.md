# Require explicit foreign export destinations

Write `@(export [c])` to request a C export. Every export spells out a nonempty list of lowercase foreign destination names. Aba module visibility is controlled independently by [`@public`](0087-require-explicit-exports-in-contract-files.md). Use `@[public (export [c])]` to expose a declaration to both audiences.

Every requested destination must succeed. Diagnose unknown and repeated destinations, unsupported declaration kinds, and signatures that a requested destination cannot represent. An explicit list keeps the set of exported interfaces fixed as Aba adds language targets. [Research and trade-offs](../research/annotation-design-review.md)
