- A `parentsDelta` of `setLenses` now costs what it changes, not what the lens holds (provisional, #1134). The key of a lens of parent rows
  has a new form, `rows-<16 hex>`; a descriptor or snapshot holding the earlier key of such a lens is refused.
- `overview` of a lens view takes `followLens: true` (provisional, #1134): the view takes the definition now registered under its lens name
  without being opened again, and with `start: {carry: true}` continues from its places.
