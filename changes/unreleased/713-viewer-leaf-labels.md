- **Fixed: `renderSvg` shows the whole label of a leaf that fits its box (#713).** A leaf label was cut at 23 characters whatever the
  box width. It is now cut by the box width: the whole label when it fits, else a prefix with an ellipsis, with the full label in a
  `<title>` (the node's `aria-label` already had it). The option `labelWidth(text, fontSize)` gives a font metric (provisional);
  the default is 7 units per character, so a default box of 180 cuts where it did (the golden SVGs are unchanged).
