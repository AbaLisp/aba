# Support checked writes to C bit-fields

The first version of the replacement C importer supports reading and writing named C bit-fields so scripts can use structs that contain them. When an Aba write exceeds the range defined by the imported field's width and signedness, report a range error before changing the struct. This prevents silent truncation and preserves neighboring fields.

Reject values known to be out of range at compile time. Check at runtime when the compiler cannot determine that the value fits.
