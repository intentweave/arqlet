// The theme of the demo page: light by default, dark when the system asks for it (prefers-color-scheme) or the visitor chose it
// with the toggle (remembered in localStorage). Loaded in the head, before the page is drawn, so there is no flash. It sets
// `data-theme` on the root element and sends `themechange` on a change. Provisional (ADR 0047).
const KEY = 'arqlet-demo-theme';
const root = document.documentElement;
const stored = () => { try { const v = localStorage.getItem(KEY); return v === 'light' || v === 'dark' ? v : null; } catch { return null; } };
const system = () => (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
const apply = theme => { root.dataset.theme = theme; document.dispatchEvent(new CustomEvent('themechange', {detail: theme})); };
root.dataset.theme = stored() ?? system();
// With no choice made, the page follows the system setting while it is open.
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => { if (!stored()) apply(system()); });
document.addEventListener('DOMContentLoaded', () => {
  const button = document.getElementById('theme-toggle');
  if (!button) return;
  const label = () => { const dark = root.dataset.theme === 'dark'; button.textContent = dark ? 'Light theme' : 'Dark theme'; button.setAttribute('aria-pressed', String(dark)); };
  label();
  button.addEventListener('click', () => {
    const next = root.dataset.theme === 'dark' ? 'light' : 'dark';
    try { localStorage.setItem(KEY, next); } catch { /* the choice lasts for this visit only */ }
    apply(next);
    label();
  });
  document.addEventListener('themechange', label);
});
