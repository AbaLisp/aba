# Preserve C type identity

Aba preserves the type identity resolved from the C declaration. A C typedef alias shares the underlying type's identity, and separately declared structs remain distinct even if their fields and layouts match. Aba rejects a call that passes a separately declared struct where the function expects the imported type.
