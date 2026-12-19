// Unified crisp SVG icon set for esb-rs Official Site & Playground (zero emojis).

function svg(body, size, extraClass) {
  var s = size || 15;
  var cls = extraClass ? ' class="svg-icon ' + extraClass + '"' : ' class="svg-icon"';
  return (
    '<svg xmlns="http://www.w3.org/2000/svg" width="' +
    s +
    '" height="' +
    s +
    '" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"' +
    cls +
    ">" +
    body +
    "</svg>"
  );
}

export const ICONS = {
  brand:
    '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 32 32" fill="none" class="svg-brand" aria-hidden="true">' +
    '<defs><linearGradient id="esb-logo-g" x1="4" y1="2" x2="28" y2="30" gradientUnits="userSpaceOnUse">' +
    '<stop offset="0%" stop-color="#fb923c"/><stop offset="55%" stop-color="#ea580c"/><stop offset="100%" stop-color="#c2410c"/>' +
    "</linearGradient></defs>" +
    '<path d="M16 2.5L27.5 9.1v13.8L16 29.5 4.5 22.9V9.1L16 2.5z" fill="url(#esb-logo-g)"/>' +
    '<path d="M16 4.4L25.9 10.1v11.8L16 27.6 6.1 21.9V10.1L16 4.4z" stroke="#fed7aa" stroke-opacity="0.35" stroke-width="1"/>' +
    '<path d="M17.8 8.2L10.4 17.4h5.1l-1.3 6.4 7.4-9.2h-5.1l1.3-6.4z" fill="#ffffff"/>' +
    "</svg>",

  todo: svg(
    '<rect x="3" y="3" width="18" height="18" rx="4"/><path d="M8.5 12.2l2.4 2.4 4.8-5.2"/>',
    16,
    "icon-todo"
  ),
  chart: svg(
    '<path d="M4 20h16"/><rect x="6" y="12" width="3" height="8" rx="1"/><rect x="11" y="7" width="3" height="13" rx="1"/><rect x="16" y="4" width="3" height="16" rx="1"/>',
    16,
    "icon-chart"
  ),
  palette: svg(
    '<path d="M12 3a9 9 0 0 0 0 18h1.5a2.5 2.5 0 0 0 0-5H13a1.5 1.5 0 0 1 0-3h4a4 4 0 0 0 4-4c0-3.3-4-6-9-6z"/>' +
      '<circle cx="7.5" cy="10.5" r="1" fill="currentColor" stroke="none"/>' +
      '<circle cx="11" cy="7.5" r="1" fill="currentColor" stroke="none"/>' +
      '<circle cx="15.5" cy="8.5" r="1" fill="currentColor" stroke="none"/>',
    16,
    "icon-palette"
  ),
  zap: svg('<polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/>', 16, "icon-zap"),
  flame: svg(
    '<path d="M12 2.5c1.2 3.2 4.5 4.8 4.5 9a5.5 5.5 0 1 1-11 0c0-2.1 1-4.1 2.4-5.4.1 1.6 1 2.7 2.2 3 .3-2.5.9-4.5 1.9-6.6z"/>',
    16,
    "icon-flame"
  ),
  layers: svg(
    '<polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 17 12 22 22 17"/><polyline points="2 12 12 17 22 12"/>',
    16,
    "icon-layers"
  ),
  play: svg('<polygon points="6 4 20 12 6 20 6 4" fill="currentColor" stroke="none"/>', 13),
  spinner: svg('<path d="M21 12a9 9 0 1 1-6.2-8.56"/>', 13, "icon-spin"),
  check: svg('<polyline points="20 6 9 17 4 12"/>', 13, "icon-check"),
  reset: svg('<path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5"/>', 13),
  boltSm: svg('<polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/>', 13),
  alert: svg(
    '<path d="M10.3 3.9L1.8 18.2A2 2 0 0 0 3.5 21h17a2 2 0 0 0 1.7-2.8L13.7 3.9a2 2 0 0 0-3.4 0z"/><line x1="12" y1="9" x2="12" y2="13"/><line x1="12" y1="17" x2="12.01" y2="17"/>',
    14
  ),
  checkCircle: svg('<circle cx="12" cy="12" r="9"/><path d="M9 12.2l2 2 4-4.4"/>', 13, "icon-check"),
  copy: svg('<rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>', 12),
};
