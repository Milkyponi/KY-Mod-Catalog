// Minimal custom geometric SVG icon set (1.75px stroke, zero emoji, aria-hidden).

const BASE = 'width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="square" stroke-linejoin="miter" aria-hidden="true"';

export const icons = {
  library: `<svg viewBox="0 0 20 20" ${BASE}><rect x="2.5" y="3.5" width="6" height="13" rx="1"/><rect x="11.5" y="3.5" width="6" height="6" rx="1"/><rect x="11.5" y="12" width="6" height="4.5" rx="1"/></svg>`,
  catalog: `<svg viewBox="0 0 20 20" ${BASE}><path d="M3 4.5h14v11H3z"/><path d="M3 8.5h14"/><path d="M7.5 4.5v11"/></svg>`,
  settings: `<svg viewBox="0 0 20 20" ${BASE}><path d="M3 5.5h8M15 5.5h2M3 10h3M10 10h7M3 14.5h10M17 14.5h0"/><circle cx="13" cy="5.5" r="2"/><circle cx="8" cy="10" r="2"/><circle cx="15" cy="14.5" r="2"/></svg>`,
  refresh: `<svg viewBox="0 0 20 20" ${BASE}><path d="M16.5 10a6.5 6.5 0 1 1-1.6-4.3"/><path d="M16.5 3.5v3.2h-3.2"/></svg>`,
  folderPlus: `<svg viewBox="0 0 20 20" ${BASE}><path d="M2.5 5.5h5l1.8 2h8.2v8.5h-15z"/><path d="M10 9.5v4.5M7.75 11.75h4.5"/></svg>`,
  folderOpen: `<svg viewBox="0 0 20 20" ${BASE}><path d="M2.5 5.5h5l1.8 2h7.2v2.5"/><path d="M2.5 15.5l1.8-6h13.2l-1.8 6z"/></svg>`,
  search: `<svg viewBox="0 0 20 20" ${BASE}><circle cx="9" cy="9" r="5.5"/><path d="M13.2 13.2L17 17"/></svg>`,
  download: `<svg viewBox="0 0 20 20" ${BASE}><path d="M10 3v9.5"/><path d="M6.5 9.2L10 12.7l3.5-3.5"/><path d="M3.5 16h13"/></svg>`,
  restore: `<svg viewBox="0 0 20 20" ${BASE}><path d="M4.5 9.5A5.8 5.8 0 1 1 6 14.2"/><path d="M4.5 5v4.5H9"/></svg>`,
  external: `<svg viewBox="0 0 20 20" ${BASE}><path d="M11 3.5h5.5V9"/><path d="M9.5 10.5l7-7"/><path d="M15.5 12v4.5h-12v-12H8"/></svg>`,
  copy: `<svg viewBox="0 0 20 20" ${BASE}><rect x="7" y="7" width="9.5" height="9.5" rx="1"/><path d="M13 7V3.5H3.5V13H7"/></svg>`,
  close: `<svg viewBox="0 0 20 20" ${BASE}><path d="M5 5l10 10M15 5L5 15"/></svg>`,
  trash: `<svg viewBox="0 0 20 20" ${BASE}><path d="M3.5 5.5h13"/><path d="M7.5 5.5V3.5h5v2"/><path d="M5.5 5.5l.8 11h7.4l.8-11"/></svg>`,
  collapse: `<svg viewBox="0 0 20 20" ${BASE}><path d="M7.5 4v12"/><path d="M14.5 7l-3 3 3 3"/></svg>`,
  expand: `<svg viewBox="0 0 20 20" ${BASE}><path d="M7.5 4v12"/><path d="M11.5 7l3 3-3 3"/></svg>`,
  shield: `<svg viewBox="0 0 20 20" ${BASE}><path d="M10 2.5l6.5 2.5v5c0 3.8-2.7 6.3-6.5 7.5-3.8-1.2-6.5-3.7-6.5-7.5V5z"/><path d="M7.2 10.2l2 2 3.8-4"/></svg>`,
  warning: `<svg viewBox="0 0 20 20" ${BASE}><path d="M10 3l7.5 13.5h-15z"/><path d="M10 8v3.5"/><path d="M10 14.2v.4"/></svg>`,
  request: `<svg viewBox="0 0 20 20" ${BASE}><path d="M3 4.5h14v9H8.5L5 16.5v-3H3z"/><path d="M10 7v4M8 9h4"/></svg>`,
};
