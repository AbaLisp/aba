# Preserve Rust Result and Option payloads

Rust `Result` and `Option` values cross into the corresponding Aba standard library variants when the payload types match. The original error value is preserved so Aba code can handle the typed error and choose when to format it as text.
