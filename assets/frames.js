// Runs before the audit script on old <frameset> pages, whose own document is empty: the
// frames' contents are moved into one <body>, so the audit measures what visitors see.
// Frames from other origins can't be read and are only counted. Returns null on any other page.
(async () => {
  if (!document.body || document.body.tagName !== 'FRAMESET') return null;
  const found = { main: '', frames: 0, read: 0, tags: document.querySelectorAll('frameset,frame').length };
  const pages = [];
  const walk = (doc, depth) => {
    for (const f of doc.querySelectorAll('frame')) {
      found.frames++;
      let d = null;
      try { d = f.contentDocument; } catch (_) {}
      if (!d || !d.body) continue;
      if (d.body.tagName === 'FRAMESET') { found.tags += d.querySelectorAll('frameset,frame').length; found.read++; if (depth < 3) walk(d, depth + 1); continue; }
      found.read++;
      pages.push({ doc: d, win: f.contentWindow, name: (f.name || 'frame').replace(/[^\w-]+/g, '-') });
    }
  };
  walk(document, 0);

  // The frame with the most text stands for the page where one address is needed (Lighthouse).
  const size = p => (p.doc.body.innerText || '').trim().length;
  const main = pages.reduce((a, b) => !a || size(b) > size(a) ? b : a, null);
  if (main) found.main = main.doc.URL;

  // Timings and requests as they were for the real page, frames included.
  const entries = performance.getEntriesByType.bind(performance);
  const paint = entries('paint');
  const requests = entries('resource');
  for (const p of pages) { try { requests.push(...p.win.performance.getEntriesByType('resource')); } catch (_) {} }

  const body = document.createElement('body');
  const sheet = document.createElement('style');
  const waits = [];
  const wait = el => waits.push(new Promise(r => { el.addEventListener('load', r, { once: true }); el.addEventListener('error', r, { once: true }); }));
  pages.forEach((p, n) => {
    const look = p.win.getComputedStyle(p.doc.body);
    const clear = /^(transparent|rgba\(.*,\s*0\))$/.test(look.backgroundColor);
    const link = p.doc.body.getAttribute('link');
    const at = `[data-frame="${n}"]`;
    let css = `:where(${at}){background-color:${clear ? '#fff' : look.backgroundColor};color:${look.color};font:${look.font};text-align:${look.textAlign}}`;
    if (link && window.CSS && CSS.supports('color', link)) css += `:where(${at} a:link){color:${link}}`;
    sheet.textContent += css;
    // Copied inside the frame first, where relative addresses still resolve against the frame.
    const copy = p.doc.createElement('div');
    copy.className = 'frame-' + p.name;
    copy.dataset.frame = n;
    for (const el of p.doc.querySelectorAll('head style, head link[rel~="stylesheet" i], head script[src]')) copy.append(el.cloneNode(true));
    for (const el of p.doc.body.childNodes) copy.append(el.cloneNode(true));
    for (const attr of ['href', 'src', 'action']) {
      for (const el of copy.querySelectorAll(`[${attr}]`)) {
        const raw = el.getAttribute(attr).trim();
        if (!raw || raw.startsWith('#')) continue;
        try { el.setAttribute(attr, new URL(raw, p.doc.baseURI).href); } catch (_) {}
      }
    }
    body.append(document.adoptNode(copy));
  });
  document.head.append(sheet);
  for (const el of body.querySelectorAll('link[rel~="stylesheet" i]')) wait(el);
  document.documentElement.replaceChild(body, document.body);
  for (const el of body.querySelectorAll('img')) if (!el.complete) wait(el);
  await Promise.race([Promise.all(waits), new Promise(r => setTimeout(r, 3000))]);
  performance.getEntriesByType = type => type === 'resource' ? requests : type === 'paint' ? paint : entries(type);
  return found;
})()
