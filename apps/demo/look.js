// The look of the scrolling page (ADR 0047, section 9.8): which tone (light or dark) each section has, which style sheet of
// @arqlet/viewer its drawing uses, and the custom properties that carry the sheet's colours to the page's CSS. Pure except `apply`,
// which writes to the DOM. The sheets are passed in (the page imports them from its vendor folder, the test from the package).
// Alternation: the sections alternate in order, and the page's own light/dark choice decides which tone the first one has (decision 4).
// Provisional.

/** The tone of section number `index` of the page: even indices are light, odd ones dark; with the dark choice it is the other way round. */
export const toneOf = (index, dark) => ((index + (dark ? 1 : 0)) % 2 === 0 ? 'light' : 'dark');

// The sheet by section and tone. Colour sheets on the stories (signal on light, volt or tide on dark), the monochrome pair for the query
// (a line drawing in which only the hits are bright). Sections where the whole drawing is shown small use the bold strokes.
const DARK = {query: 'monoDark', lenses: 'tide', 'drill-down': 'tide', 'lens-expression': 'tide', partial: 'tide', explorer: 'tide'};
const BOLD = new Set(['edit']);
/** The name of the sheet of section `id` in `tone`: signal, signalBold, volt, voltBold, tide, monoLight or monoDark. */
export function sheetNameOf(id, tone) {
  if (tone === 'light') return id === 'query' ? 'monoLight' : BOLD.has(id) || id === 'partial' ? 'signalBold' : 'signal';
  return DARK[id] ?? (BOLD.has(id) ? 'voltBold' : 'volt');
}
/** Line drawing and the dim level of the monochrome sheets: dimmed text keeps at least 3:1 against the surface (tested in look.test.mjs). */
export const MONO_EXTRAS = {lineDrawing: true, dimOpacity: 0.5};

/** `sheets` = {signal, signalBold, volt, voltBold, tide, monoLight, monoDark}; `order` = the section ids in page order (header and footer follow the first and the last). */
export function makeLook({order, sheets, dark = () => document.documentElement.dataset.theme === 'dark'}) {
  const cache = new Map();
  const toneAt = id => toneOf(Math.max(0, order.indexOf(id)), dark());
  const api = {
    order,
    toneOf: toneAt,
    sheetNameOf: id => sheetNameOf(id, toneAt(id)),
    /** The sheet for `renderSvg`; the same object for the same name, so nothing is rebuilt on a scroll. */
    sheetOf(id) {
      const name = api.sheetNameOf(id);
      if (!cache.has(name)) cache.set(name, name.startsWith('mono') ? {...sheets[name], ...MONO_EXTRAS} : sheets[name]);
      return cache.get(name);
    },
    /**
     * Sets `data-tone`, `data-sheet` and the custom properties on each element of `elements` (`{id: element}`). `as` maps a key that is
     * not a section to `[section id, flip]`: it takes that section's sheet and, with `flip`, the other tone (the footer after the last section).
     */
    apply(elements, as = {}) {
      for (const [key, element] of Object.entries(elements)) {
        const [id, flip] = as[key] ?? [key, false];
        const tone = flip ? (toneAt(id) === 'light' ? 'dark' : 'light') : toneAt(id);
        const name = sheetNameOf(id, tone), page = sheets[name].page;
        element.dataset.tone = tone;
        element.dataset.sheet = name;
        const s = element.style;
        const gradient = page.surfaceGradient;
        s.setProperty('--bg', page.surface);
        s.setProperty('--bg-from', gradient?.from ?? page.surface);
        s.setProperty('--bg-to', gradient?.to ?? page.surface);
        s.setProperty('--grad-from', page.gradient?.from ?? page.ink);
        s.setProperty('--grad-to', page.gradient?.to ?? page.ink);
        // The explorer is a tool with its own colours (explorer-style.js); the stories take the sheet's.
        if (id !== 'explorer') { s.setProperty('--canvas', page.surface); s.setProperty('--text', page.ink); s.setProperty('--accent', page.accent); }
      }
    },
  };
  return api;
}
