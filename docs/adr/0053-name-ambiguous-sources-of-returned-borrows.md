# Name ambiguous sources of returned borrows

Aba infers the source of a returned borrow when exactly one input can supply it. When several inputs could supply it, the contract names its source. This keeps common contracts short and makes the choice explicit when it affects callers.
