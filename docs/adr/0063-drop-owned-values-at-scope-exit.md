# Drop owned values at scope exit

An owned value is dropped when its owner's scope ends, including on an early return. A value moved to a new owner is dropped according to that owner's scope. This lets Rust values release their resources at a predictable point.
