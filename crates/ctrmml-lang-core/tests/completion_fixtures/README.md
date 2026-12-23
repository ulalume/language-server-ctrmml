# Completion fixtures

Each case gives a document, a cursor and what `completion_plan` returns. When
the plan needs data and the case has some, `completion_resolve` runs too.

- `pos`: `{line, character}`, 0-based, UTF-16 units.
- `settings`: `CompletionSettings` keys that differ from the default.
- `data`: a `DataPayload`.
- `expect.plan`: `"done"` or `{"needs": <data key>}`.
- `expect.items`: every item. For long lists `count` and `items_spot`, whose
  items have an `index`.

Items list only the fields to check:

- `range` is always on the cursor line.
- `insert` is the text, `insert_format` is `plain` or `snippet`.
- `documentation_contains` is a part of the documentation.
- `assert_absent` lists fields without a value.
