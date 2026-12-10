(async () => {
  const trackerScan = (() => {
    const VENDORS = [
      ['Google Tag Manager / gtag', 'googletagmanager.com'],
      ['Google Analytics', 'google-analytics.com'],
      ['Google Ads / DoubleClick', 'doubleclick.net|googleadservices.com|googlesyndication.com|pagead'],
      ['Firebase', 'firebaseio.com|firebase'],
      ['Meta Pixel', 'connect.facebook.net|facebook.com/tr|fbevents'],
      ['X (Twitter) Pixel', 'ads-twitter.com|analytics.twitter.com'],
      ['LinkedIn Insight Tag', 'snap.licdn.com|licdn.com/px|licdn.com/li'],
      ['TikTok Pixel', 'analytics.tiktok.com|tiktok.com/i18n/pixel'],
      ['Pinterest Tag', 'ct.pinterest.com|pintrk'],
      ['Snap Pixel', 'sc-static.net|snap.ugc'],
      ['Bing / Microsoft UET', 'bat.bing.com'],
      ['Microsoft Clarity', 'clarity.ms'],
      ['Hotjar', 'hotjar.com'],
      ['Smartlook', 'smartlook.com'],
      ['Mouseflow', 'mouseflow.com'],
      ['Lucky Orange', 'luckyorange.com'],
      ['Crazy Egg', 'crazyegg.com'],
      ['FullStory', 'fullstory.com|fs-scripts'],
      ['LogRocket', 'logrocket.com|lr-ingest'],
      ['Glassbox', 'glassbox'],
      ['Contentsquare', 'contentsquare'],
      ['Mixpanel', 'mixpanel.com'],
      ['Amplitude', 'amplitude.com|amp.analytics'],
      ['Segment', 'segment.com|segment.io'],
      ['Heap', 'heapanalytics.com|heap.io'],
      ['Pendo', 'pendo.io'],
      ['VWO', 'visualwebsiteoptimizer.com|vwo.com'],
      ['Optimizely', 'optimizely.com'],
      ['AB Tasty', 'abtasty.com'],
      ['HubSpot', 'hs-scripts.com|hs-analytics.net|hscollectedforms|hubspot'],
      ['Marketo', 'marketo.com|munchkin'],
      ['Pardot', 'pardot.com'],
      ['Mailchimp', 'mailchimp.com|list-manage.com'],
      ['Klaviyo', 'klaviyo.com'],
      ['Braze / Appboy', 'braze.com|appboy.com'],
      ['Intercom', 'intercom.io|intercomcdn'],
      ['Drift', 'drift.com|driftt.com'],
      ['Zendesk', 'zdassets.com|zendesk'],
      ['Sentry', 'sentry.io|sentry-cdn.com|ingest.sentry'],
      ['New Relic', 'newrelic.com|nr-data.net'],
      ['Datadog RUM', 'datadoghq'],
      ['Quantcast', 'quantserve.com|quantcast'],
      ['comScore', 'scorecardresearch.com'],
      ['Chartbeat', 'chartbeat.com'],
      ['Parse.ly', 'parsely.com'],
      ['Yandex Metrica', 'mc.yandex.ru|metrika'],
      ['Matomo / Piwik', 'matomo|piwik'],
      ['Plausible', 'plausible.io'],
      ['Fathom', 'usefathom.com'],
      ['StatCounter', 'statcounter.com'],
      ['Cloudflare Insights', 'cloudflareinsights.com'],
      ['Criteo', 'criteo'],
      ['Taboola', 'taboola.com'],
      ['Outbrain', 'outbrain.com|zemanta'],
      ['Amazon Ads', 'amazon-adsystem.com'],
      ['OpenX', 'openx.net'],
      ['PubMatic', 'pubmatic.com'],
      ['Rubicon Project', 'rubiconproject.com'],
      ['Xandr / AppNexus', 'adnxs.com|appnexus'],
      ['Index Exchange', 'indexexchange.com|casalemedia.com'],
      ['Teads', 'teads.tv'],
      ['TripleLift', 'triplelift.com'],
      ['ShareThrough', 'sharethrough.com'],
      ['Yieldmo', 'yieldmo.com'],
      ['Media.net', 'media.net'],
      ['Ezoic', 'ezoic'],
      ['LiveRamp', 'rlcdn.com|liveramp'],
      ['Oracle Moat', 'moatads.com'],
      ['DoubleVerify', 'doubleverify.com'],
      ['Integral Ad Science', 'adsafeprotected.com'],
      ['OneTrust', 'onetrust.com|cookielaw.org'],
      ['Cookiebot', 'cookiebot.com'],
      ['TrustArc', 'trustarc.com'],
      ['Osano', 'osano.com'],
      ['Sourcepoint', 'sourcepoint']
    ];
    const PURPOSE = {
      'Google Tag Manager / gtag': 'Tag manager: loads and controls other analytics and marketing scripts',
      'Google Analytics': 'Analytics: measures visits, pages viewed and visitor behaviour',
      'Google Ads / DoubleClick': 'Advertising: ad serving and conversion/retargeting tracking',
      'Firebase': 'App backend: analytics, push, auth or database for the site',
      'Meta Pixel': 'Advertising: tracks visitors for Facebook/Instagram ad targeting and conversions',
      'X (Twitter) Pixel': 'Advertising: conversion tracking and ad targeting on X',
      'LinkedIn Insight Tag': 'Advertising: B2B conversion tracking and audience targeting on LinkedIn',
      'TikTok Pixel': 'Advertising: conversion tracking and ad targeting on TikTok',
      'Pinterest Tag': 'Advertising: conversion tracking and ad targeting on Pinterest',
      'Snap Pixel': 'Advertising: conversion tracking and ad targeting on Snapchat',
      'Bing / Microsoft UET': 'Advertising: conversion tracking for Microsoft/Bing ads',
      'Microsoft Clarity': 'Session replay: heatmaps and recordings of how visitors use the page',
      'Hotjar': 'Session replay: heatmaps, recordings and feedback polls',
      'Smartlook': 'Session replay: recordings and heatmaps of visitor sessions',
      'Mouseflow': 'Session replay: recordings and heatmaps of visitor sessions',
      'Lucky Orange': 'Session replay: recordings, heatmaps and live chat',
      'Crazy Egg': 'Session replay: heatmaps and click tracking',
      'FullStory': 'Session replay: records clicks, scrolls and typing to replay sessions',
      'LogRocket': 'Session replay: records sessions and errors for debugging',
      'Glassbox': 'Session replay: records visitor sessions for analytics',
      'Contentsquare': 'Analytics: experience analytics, heatmaps and session replay',
      'Mixpanel': 'Analytics: product analytics on user actions and funnels',
      'Amplitude': 'Analytics: product analytics on user actions and funnels',
      'Segment': 'Data pipeline: collects events and forwards them to other analytics/ad tools',
      'Heap': 'Analytics: auto-captures every click and page view',
      'Pendo': 'Analytics: product usage tracking and in-app guides',
      'VWO': 'A/B testing: runs page experiments and personalisation',
      'Optimizely': 'A/B testing: runs page experiments and personalisation',
      'AB Tasty': 'A/B testing: runs page experiments and personalisation',
      'HubSpot': 'Marketing/CRM: tracks visitors, forms and chat to build contact profiles',
      'Marketo': 'Marketing automation: tracks visitors for lead scoring and email campaigns',
      'Pardot': 'Marketing automation: tracks visitors for lead scoring and email campaigns',
      'Mailchimp': 'Email marketing: sign-up forms and campaign tracking',
      'Klaviyo': 'Email/SMS marketing: tracks browsing for targeted messages',
      'Braze / Appboy': 'Customer engagement: push, email and in-app messaging',
      'Intercom': 'Support: live chat and messenger widget',
      'Drift': 'Support/sales: live chat and chatbot widget',
      'Zendesk': 'Support: help desk and chat widget',
      'Sentry': 'Error monitoring: reports crashes and script errors to developers',
      'New Relic': 'Performance monitoring: page speed and error reporting',
      'Datadog RUM': 'Performance monitoring: real-user speed and error reporting',
      'Quantcast': 'Advertising/measurement: audience measurement and ad targeting',
      'comScore': 'Measurement: audience measurement panels and market research',
      'Chartbeat': 'Analytics: real-time readership analytics for publishers',
      'Parse.ly': 'Analytics: content/readership analytics for publishers',
      'Yandex Metrica': 'Analytics: visits, heatmaps and session replay by Yandex',
      'Matomo / Piwik': 'Analytics: visit and page statistics (often self-hosted)',
      'Plausible': 'Analytics: privacy-friendly page statistics, no cookies',
      'Fathom': 'Analytics: privacy-friendly page statistics, no cookies',
      'StatCounter': 'Analytics: visit counter and page statistics',
      'Cloudflare Insights': 'Analytics: Cloudflare web analytics and performance beacon',
      'Criteo': 'Advertising: retargeting ads that follow you across sites',
      'Taboola': 'Advertising: sponsored content recommendations',
      'Outbrain': 'Advertising: sponsored content recommendations',
      'Amazon Ads': 'Advertising: Amazon ad exchange and retargeting',
      'OpenX': 'Advertising: ad exchange that auctions ad slots',
      'PubMatic': 'Advertising: ad exchange that auctions ad slots',
      'Rubicon Project': 'Advertising: ad exchange that auctions ad slots',
      'Xandr / AppNexus': 'Advertising: ad exchange that auctions ad slots',
      'Index Exchange': 'Advertising: ad exchange that auctions ad slots',
      'Teads': 'Advertising: video ad network',
      'TripleLift': 'Advertising: native ad network',
      'ShareThrough': 'Advertising: native ad network',
      'Yieldmo': 'Advertising: mobile ad network',
      'Media.net': 'Advertising: contextual ad network',
      'Ezoic': 'Advertising: ad optimisation and monetisation platform',
      'LiveRamp': 'Advertising: identity resolution linking you across sites for ad targeting',
      'Oracle Moat': 'Ad verification: measures ad viewability and attention',
      'DoubleVerify': 'Ad verification: checks ad viewability and fraud',
      'Integral Ad Science': 'Ad verification: checks ad viewability and fraud',
      'OneTrust': 'Consent: cookie banner / consent management',
      'Cookiebot': 'Consent: cookie banner / consent management',
      'TrustArc': 'Consent: cookie banner / consent management',
      'Osano': 'Consent: cookie banner / consent management',
      'Sourcepoint': 'Consent: cookie banner / consent management'
    };
    const purposeOf = function(name) { return PURPOSE[name] || ''; };
    const vendorFor = function(u) {
      const lower = String(u).toLowerCase();
      for (let i = 0; i < VENDORS.length; i++) {
        const patterns = VENDORS[i][1].split('|');
        for (let j = 0; j < patterns.length; j++) {
          if (lower.indexOf(patterns[j]) > -1) return VENDORS[i][0];
        }
      }
      return '';
    };
    const INFRA = [
      ['Google Fonts', 'fonts.googleapis.com|fonts.gstatic.com', 'Fonts: serves web fonts (the font request can reveal your IP to Google)'],
      ['Adobe Fonts', 'typekit.net|use.typekit', 'Fonts: serves web fonts'],
      ['Font Awesome', 'fontawesome.com', 'Icons: serves icon fonts'],
      ['Cloudflare CDN', 'cdnjs.cloudflare.com|cloudflare.com|cdn-cgi', 'CDN: delivers scripts, styles and images faster'],
      ['jsDelivr', 'jsdelivr.net', 'CDN: delivers open-source JS/CSS libraries'],
      ['unpkg', 'unpkg.com', 'CDN: delivers npm packages'],
      ['Google Hosted Libraries', 'ajax.googleapis.com|googleapis.com', 'CDN/API: Google-hosted libraries and APIs'],
      ['Google static content', 'gstatic.com|googleusercontent.com|ggpht.com', 'CDN: Google-hosted images and assets'],
      ['jQuery CDN', 'code.jquery.com', 'CDN: delivers jQuery'],
      ['Bootstrap CDN', 'bootstrapcdn.com', 'CDN: delivers Bootstrap'],
      ['Akamai', 'akamaihd.net|akamaized.net|edgekey.net', 'CDN: delivers content from edge servers'],
      ['Fastly', 'fastly.net|fastlylb.net', 'CDN: delivers content from edge servers'],
      ['Amazon CloudFront / S3', 'cloudfront.net|amazonaws.com', 'CDN/hosting: delivers files from Amazon servers'],
      ['Azure CDN', 'azureedge.net|azurefd.net|blob.core.windows.net', 'CDN/hosting: delivers files from Microsoft servers'],
      ['Vercel / Netlify', 'vercel.app|vercel-insights|netlify.app|netlify.com', 'Hosting: serves site assets'],
      ['WordPress / Gravatar', 'wp.com|wordpress.com|gravatar.com', 'CMS: WordPress-hosted assets and avatars'],
      ['Shopify', 'shopify.com|shopifycdn.com|myshopify.com', 'E-commerce: store assets and checkout'],
      ['Wix / Squarespace', 'wixstatic.com|parastorage.com|squarespace.com|sqspcdn.com', 'Site builder: hosted site assets'],
      ['YouTube', 'youtube.com|ytimg.com|youtube-nocookie.com|googlevideo.com', 'Video: embedded player and thumbnails'],
      ['Vimeo', 'vimeo.com|vimeocdn.com', 'Video: embedded player'],
      ['Twitch', 'twitch.tv|ttvnw.net', 'Video: embedded player'],
      ['Spotify', 'spotify.com|scdn.co', 'Audio: embedded player'],
      ['Google Maps', 'maps.google|maps.gstatic', 'Maps: embedded map'],
      ['Mapbox / OpenStreetMap', 'mapbox.com|openstreetmap.org', 'Maps: map tiles'],
      ['Google reCAPTCHA', 'recaptcha.net|google.com/recaptcha', 'Anti-bot: CAPTCHA that also profiles visitors'],
      ['hCaptcha', 'hcaptcha.com', 'Anti-bot: CAPTCHA'],
      ['Cloudflare Turnstile', 'challenges.cloudflare.com', 'Anti-bot: CAPTCHA alternative'],
      ['Stripe', 'stripe.com|stripe.network', 'Payments: card checkout and fraud detection'],
      ['PayPal', 'paypal.com|paypalobjects.com', 'Payments: checkout buttons'],
      ['Facebook / Instagram embeds', 'facebook.com|fbcdn.net|instagram.com|cdninstagram.com', 'Social: embeds and like buttons (can track visitors)'],
      ['X (Twitter) embeds', 'twitter.com|twimg.com|x.com', 'Social: embedded posts and share buttons'],
      ['Disqus', 'disqus.com|disquscdn.com', 'Comments: embedded discussion widget (also tracks)'],
      ['Gravity / Giphy / Tenor', 'giphy.com|tenor.com', 'Media: GIF embeds'],
      ['Wikimedia', 'wikimedia.org|wikipedia.org', 'Media: images and content'],
      ['Imgur / Unsplash / Pexels', 'imgur.com|unsplash.com|pexels.com', 'Media: hosted images'],
      ['Cloudinary / imgix', 'cloudinary.com|imgix.net', 'Media: image resizing and delivery'],
      ['GitHub', 'github.io|githubusercontent.com|github.com', 'Hosting: GitHub-hosted files'],
      ['Algolia', 'algolia.net|algolianet.com|algolia.io', 'Search: on-site search service'],
      ['Auth0 / Okta', 'auth0.com|okta.com', 'Login: sign-in service'],
      ['Google Sign-In', 'accounts.google.com', 'Login: Google sign-in button']
    ];
    const infraFor = function(u) {
      const lower = String(u).toLowerCase();
      for (let i = 0; i < INFRA.length; i++) {
        const patterns = INFRA[i][1].split('|');
        for (let j = 0; j < patterns.length; j++) {
          if (lower.indexOf(patterns[j]) > -1) return { name: INFRA[i][0], purpose: INFRA[i][2] };
        }
      }
      return null;
    };
    const sameSite = function(h) {
      const a = h.split('.').slice(-2).join('.'), b = location.hostname.split('.').slice(-2).join('.');
      return a === b;
    };
    const COOKIES = [
      ['_ga', 'Google Analytics'], ['_gid', 'Google Analytics'], ['_gat', 'Google Analytics'],
      ['_gcl', 'Google Ads'], ['IDE', 'Google Ads / DoubleClick'], ['test_cookie', 'Google Ads / DoubleClick'],
      ['_fbp', 'Meta Pixel'], ['fr', 'Meta Pixel'],
      ['__hstc', 'HubSpot'], ['__hssc', 'HubSpot'], ['__hssrc', 'HubSpot'], ['hubspotutk', 'HubSpot'],
      ['_hj', 'Hotjar'], ['_clck', 'Microsoft Clarity'], ['_clsk', 'Microsoft Clarity'],
      ['_uet', 'Bing / Microsoft UET'], ['_ttp', 'TikTok Pixel'], ['_pin_unauth', 'Pinterest Tag'],
      ['li_sugr', 'LinkedIn Insight Tag'], ['bcookie', 'LinkedIn Insight Tag'], ['lidc', 'LinkedIn Insight Tag'],
      ['mp_', 'Mixpanel'], ['amp_', 'Amplitude'], ['ajs_', 'Segment'], ['_pk_', 'Matomo / Piwik'],
      ['cto_', 'Criteo'], ['__qca', 'Quantcast'], ['__gads', 'Google Ads / DoubleClick']
    ];
    const found = [];
    const seen = {};
    const push = function(name, kind, detail) {
      const key = name + '|' + detail;
      if (seen[key]) return;
      seen[key] = true;
      found.push({ n: name, k: kind, d: detail, p: purposeOf(name) });
    };
    const urls = [];
    try { performance.getEntriesByType('resource').forEach(function(e) { urls.push(e.name); }); } catch (_) {}
    document.querySelectorAll('script[src],img[src],iframe[src],link[href],source[src],video[src],audio[src]').forEach(function(el) {
      const u = el.src || el.href;
      if (u) urls.push(u);
    });
    urls.forEach(function(u) {
      if (typeof u !== 'string' || u.indexOf('http') !== 0) return;
      const lower = u.toLowerCase();
      for (let i = 0; i < VENDORS.length; i++) {
        const patterns = VENDORS[i][1].split('|');
        for (let j = 0; j < patterns.length; j++) {
          if (lower.indexOf(patterns[j]) > -1) {
            let host = u.slice(0, 60);
            try { host = new URL(u).hostname; } catch (_) {}
            push(VENDORS[i][0], 'script', host);
            return;
          }
        }
      }
    });
    let cookies = '';
    try { cookies = document.cookie || ''; } catch (_) {}
    cookies.split(';').forEach(function(part) {
      const raw = part.split('=')[0].trim();
      if (!raw) return;
      const lowered = raw.toLowerCase();
      for (let i = 0; i < COOKIES.length; i++) {
        const prefix = COOKIES[i][0].replace(/\*$/, '').toLowerCase();
        if (lowered.indexOf(prefix) === 0) { push(COOKIES[i][1], 'cookie', raw); return; }
      }
    });
    return { found: found, vendorFor: vendorFor, purposeOf: purposeOf, infraFor: infraFor, sameSite: sameSite };
  })();
  const trackerHits = trackerScan.found;
  // Extra accessibility checks (WCAG 2.1 AA oriented).
  const a11yExtras = (() => {
    const parse = (c) => { const m = (c || '').match(/rgba?\(([^)]+)\)/); if (!m) return null; const p = m[1].split(/[ ,\/]+/).filter(Boolean).map(Number); return { r: p[0], g: p[1], b: p[2], a: p.length > 3 ? p[3] : 1 }; };
    const lum = (c) => { const f = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }; return 0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b); };
    const background = (el) => { for (let n = el; n && n.nodeType === 1; n = n.parentElement) { const st = getComputedStyle(n); if (st.backgroundImage && st.backgroundImage !== 'none') return null; const c = parse(st.backgroundColor); if (c && c.a > 0.9) return c; } return { r: 255, g: 255, b: 255, a: 1 }; };
    let lowContrast = 0, contrastChecked = 0;
    // Element-level findings for the report's Accessibility tab. The elements are
    // kept on window so the native side can scroll to and screenshot each one.
    const hex = (c) => '#' + [c.r, c.g, c.b].map(v => Math.round(v).toString(16).padStart(2, '0')).join('');
    const describe = (el) => {
      const parts = [];
      for (let n = el, depth = 0; n && n.nodeType === 1 && depth < 3; n = n.parentElement, depth++) {
        let s = n.tagName.toLowerCase();
        if (n.id) { parts.unshift(s + '#' + n.id); break; }
        const cls = [...n.classList].filter(c => !/^\d/.test(c)).slice(0, 2);
        if (cls.length) s += '.' + cls.join('.');
        parts.unshift(s);
      }
      return parts.join(' > ');
    };
    const snippet = (t) => (t || '').trim().replace(/\s+/g, ' ').slice(0, 90);
    const issueTargets = [], issues = [], contrastGroups = {};
    const addIssue = (el, info) => { if (issues.length >= 30) return; issueTargets.push(el); issues.push(Object.assign({ sel: describe(el), shot: issueTargets.length - 1 }, info)); };
    const walker = document.createTreeWalker(document.body || document.documentElement, NodeFilter.SHOW_TEXT);
    const checkedParents = new Set();
    while (walker.nextNode() && contrastChecked < 400) {
      const node = walker.currentNode;
      const el = node.parentElement;
      if (!el || checkedParents.has(el) || !(node.nodeValue || '').trim()) continue;
      checkedParents.add(el);
      const st = getComputedStyle(el);
      if (st.visibility === 'hidden' || st.display === 'none' || parseFloat(st.opacity) === 0) continue;
      const rect = el.getBoundingClientRect();
      if (rect.width === 0 || rect.height === 0) continue;
      const fg = parse(st.color), bg = background(el);
      if (!fg || !bg || fg.a < 0.9) continue;
      contrastChecked++;
      const l1 = lum(fg), l2 = lum(bg);
      const ratio = (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
      const size = parseFloat(st.fontSize) || 16;
      const large = size >= 24 || (size >= 18.66 && (parseInt(st.fontWeight, 10) || 400) >= 700);
      const need = large ? 3 : 4.5;
      if (ratio < need) {
        lowContrast++;
        // One finding per colour pair: the fix is usually a single CSS colour.
        const key = hex(fg) + '|' + hex(bg) + '|' + need;
        if (contrastGroups[key]) { contrastGroups[key].count++; continue; }
        if (Object.keys(contrastGroups).length >= 15) continue;
        const hint = l1 > l2 ? 'lighten the text or darken the background' : 'darken the text or lighten the background';
        addIssue(el, {
          kind: 'contrast', label: 'Low text contrast',
          text: snippet(node.nodeValue), fg: hex(fg), bg: hex(bg),
          ratio: Math.round(ratio * 100) / 100, need: need,
          size: Math.round(size * 10) / 10, weight: parseInt(st.fontWeight, 10) || 400,
          detail: hex(fg) + ' text on ' + hex(bg) + ' is ' + (Math.round(ratio * 100) / 100) + ':1, needs ' + need + ':1 (' + (large ? 'large' : 'normal') + ' text, ' + Math.round(size) + 'px) — ' + hint + '.'
        });
        contrastGroups[key] = issues[issues.length - 1];
        contrastGroups[key].count = 1;
      }
    }
    // Other element-level failures, a few of each so the tab stays readable.
    const visible = (e) => { const r = e.getBoundingClientRect(); const st = getComputedStyle(e); return r.width > 0 && r.height > 0 && st.visibility !== 'hidden' && st.display !== 'none'; };
    const accName = (e) => (e.getAttribute('aria-label') || '').trim() || (e.getAttribute('aria-labelledby') ? 'x' : '') || (e.getAttribute('title') || '').trim() || (e.textContent || '').trim() || (e.querySelector('img[alt]:not([alt=""]),svg title') ? 'x' : '');
    const take = (list, n, fn) => list.filter(visible).slice(0, n).forEach(fn);
    take([...document.images].filter(i => !i.hasAttribute('alt')), 4, i => addIssue(i, { kind: 'alt', label: 'Image without alt text', text: (i.currentSrc || i.src || '').split('/').pop().slice(0, 80), detail: 'Add alt="…" describing the image, or alt="" if it is decorative.' }));
    take([...document.querySelectorAll('button,[role="button"]')].filter(b => !accName(b)), 4, b => addIssue(b, { kind: 'name', label: 'Button without a name', text: '', detail: 'Screen readers announce just "button". Add visible text or aria-label.' }));
    take([...document.querySelectorAll('a[href]')].filter(a => !accName(a)), 4, a => addIssue(a, { kind: 'name', label: 'Link without a name', text: (a.getAttribute('href') || '').slice(0, 80), detail: 'Screen readers announce just "link". Add text, aria-label, or alt text on the image inside.' }));
    take([...document.querySelectorAll('input:not([type="hidden"]):not([type="submit"]):not([type="button"]):not([type="image"]),select,textarea')].filter(f => !(f.labels && f.labels.length) && !f.getAttribute('aria-label') && !f.getAttribute('aria-labelledby') && !f.getAttribute('title')), 4, f => addIssue(f, { kind: 'label', label: 'Form field without a label', text: f.getAttribute('placeholder') || f.getAttribute('name') || '', detail: 'A placeholder is not a label. Add a <label for> or aria-label.' }));
    try { window.__3csA11yTargets = issueTargets; } catch (_) {}
    const viewport = (document.querySelector('meta[name="viewport" i]')?.content || '').toLowerCase();
    const maxScale = parseFloat((viewport.match(/maximum-scale\s*=\s*([\d.]+)/) || [])[1]);
    const focusable = 'a[href],button,input:not([type="hidden"]),select,textarea,[tabindex]:not([tabindex="-1"]),[contenteditable="true"]';
    const placeholderAlt = /^(image|img|photo|picture|graphic|icon|logo|untitled|dsc[\d_]*|img[_-]?\d+)$|\.(png|jpe?g|gif|webp|svg|avif)$/i;
    return {
      contrastChecked,
      lowContrastText: lowContrast,
      a11yIssues: issues,
      positiveTabindex: [...document.querySelectorAll('[tabindex]')].filter(e => parseInt(e.getAttribute('tabindex'), 10) > 0).length,
      zoomDisabled: /user-scalable\s*=\s*(no|0)/.test(viewport) || (!isNaN(maxScale) && maxScale < 2),
      hiddenFocusable: [...document.querySelectorAll('[aria-hidden="true"]')].filter(h => h.matches(focusable) || h.querySelector(focusable)).length,
      autoplayWithSound: [...document.querySelectorAll('video[autoplay],audio[autoplay]')].filter(m => !m.muted).length,
      placeholderAltText: [...document.images].filter(i => placeholderAlt.test((i.getAttribute('alt') || '').trim())).length,
      unnamedImageRoles: [...document.querySelectorAll('[role="img"]')].filter(e => !e.getAttribute('aria-label') && !e.getAttribute('aria-labelledby') && !e.getAttribute('title')).length,
      smallTapTargets: [...document.querySelectorAll('a[href],button,[role="button"],input[type="checkbox"],input[type="radio"]')].filter(e => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0 && (r.width < 24 || r.height < 24) && getComputedStyle(e).display !== 'inline'; }).length
    };
  })();
  // Link structure (internal linking / outbound profile), heading hierarchy and keywords.
  const seoIntel = (() => {
    const host = location.hostname.replace(/^www\./, '');
    const pageKey = location.origin + location.pathname;
    const internal = [], external = [];
    document.querySelectorAll('a[href]').forEach(a => {
      const raw = a.getAttribute('href') || '';
      if (!raw || raw.charAt(0) === '#' || /^(javascript:|mailto:|tel:|sms:|data:)/i.test(raw)) return;
      let u; try { u = new URL(a.href, location.href); } catch (_) { return; }
      if (!/^https?:$/.test(u.protocol)) return;
      const rel = (a.getAttribute('rel') || '').toLowerCase();
      const text = ((a.textContent || '').trim().replace(/\s+/g, ' ') || a.getAttribute('aria-label') || a.querySelector('img[alt]')?.getAttribute('alt') || '').slice(0, 80);
      const h = u.hostname.replace(/^www\./, '');
      const entry = {
        u: u.origin + u.pathname + u.search, h: h, t: text,
        nf: /nofollow/.test(rel), sp: /sponsored/.test(rel), ugc: /\bugc\b/.test(rel),
        r: a.closest('nav,[role="navigation"]') ? 'nav' : a.closest('footer') ? 'footer' : a.closest('header') ? 'header' : a.closest('aside') ? 'aside' : 'content',
        d: u.pathname.split('/').filter(Boolean).length, q: !!u.search
      };
      (h === host || h.endsWith('.' + host) ? internal : external).push(entry);
    });
    const tally = (list, keyFn, sample) => {
      const map = {};
      list.forEach(e => { const k = keyFn(e); if (!map[k]) map[k] = { k: k, n: 0, t: sample ? sample(e) : '' }; map[k].n++; if (sample && !map[k].t) map[k].t = sample(e); });
      return Object.values(map).sort((a, b) => b.n - a.n);
    };
    const internalTargets = tally(internal.filter(e => e.u !== pageKey), e => e.u, e => e.t);
    const externalDomains = tally(external, e => e.h);
    const regions = { nav: 0, header: 0, footer: 0, aside: 0, content: 0 };
    internal.forEach(e => { regions[e.r]++; });
    const stopRaw = 'the and for are but not you all can had her was one our out has have this that with from they will would there their what about which when your said each she how been were more some than them these into only other then also any may its just like over such very where who while his him did get got use used using le la les un une des du de et en au aux ce ces cet cette son sa ses leur leurs mon ma mes ton ta tes notre nos votre vos qui que quoi dont est sont être avoir pas plus par pour sur avec dans sans sous comme mais ou donc car ni il elle ils elles nous vous je tu on se ne été fait faire peut très aussi tout tous toute toutes bien entre vers chez cela ceci celui celle ainsi alors afin après avant depuis lors même autre autres deux quel quelle quels quelles chaque ces ceux dès encore jamais déjà puis donc soit si non oui voir peu fois cet être suis es sommes êtes étaient était sera seront ont avons avez avait avaient aura auront fait faits faire fois sera ici là après cependant pourtant lorsque puisque parce quand comment pourquoi où mais ils elles notre nos vos leur leurs aux avec chez dont sous sur vers was were been being does doing done should could might must shall let many much most both few those here there than then now our ours his hers its theirs themselves yourself myself being because before after above below between through during without within across against along around among';
    const STOP = new Set(stopRaw.split(' '));
    const scope = document.querySelector('main,article,[role="main"]');
    let text = (scope && (scope.innerText || '').trim().split(/\s+/).length >= 100 ? scope : document.body)?.innerText || '';
    // Strip French elisions (l'audit → audit, qu'il → il) and English possessives so they don't count as separate words.
    const words = (text.toLowerCase().match(/[\p{L}\p{N}][\p{L}\p{N}'’-]*/gu) || [])
      .map(w => w.replace(/^(?:l|d|j|m|t|s|n|c|qu|jusqu|lorsqu|puisqu|quelqu)['’]/, '').replace(/['’]s$/, '').replace(/^[-'’]+|[-'’]+$/g, ''))
      .filter(Boolean);
    // Light stemming so « chat »/« chats », « link »/« links »/« linking » count as one keyword.
    const stem = w => {
      let s = w;
      if (s.length <= 3) return s;
      if (/eaux$/.test(s)) s = s.slice(0, -1);
      else if (/aux$/.test(s) && s.length > 4) s = s.slice(0, -3) + 'al';
      else if (/ies$/.test(s) && s.length > 4) s = s.slice(0, -3) + 'y';
      else if (/(ing|ment)$/.test(s) && s.length > 6) s = s.replace(/(ing|ment)$/, '');
      else if (/ed$/.test(s) && s.length > 5) s = s.slice(0, -2);
      else if (/[sx]$/.test(s) && !/(ss|us)$/.test(s)) s = s.slice(0, -1);
      if (/e$/.test(s) && s.length > 4) s = s.slice(0, -1);
      return s;
    };
    const lower = s => (s || '').toLowerCase();
    const tokens = s => (lower(s).match(/[\p{L}\p{N}][\p{L}\p{N}'’-]*/gu) || []).map(w => w.replace(/^(?:l|d|j|m|t|s|n|c|qu|jusqu|lorsqu|puisqu|quelqu)['’]/, '').replace(/['’]s$/, '').replace(/^[-'’]+|[-'’]+$/g, '')).filter(Boolean);
    const stemSet = s => new Set(tokens(s).map(stem));
    const good = w => w.length >= 3 && !STOP.has(w) && !/^\d+$/.test(w);
    // stem -> { n: total count, forms: { surface form: count } }
    const uni = {}, bi = {};
    const bump = (map, key, form) => { const e = map[key] || (map[key] = { n: 0, forms: {} }); e.n++; e.forms[form] = (e.forms[form] || 0) + 1; };
    words.forEach((w, i) => {
      if (good(w)) bump(uni, stem(w), w);
      const next = words[i + 1];
      if (next && good(w) && good(next)) bump(bi, stem(w) + ' ' + stem(next), w + ' ' + next);
    });
    const total = Math.max(1, words.length);
    const top = (map, limit) => Object.entries(map).filter(e => e[1].n >= 2).sort((a, b) => b[1].n - a[1].n).slice(0, limit).map(e => {
      const form = Object.entries(e[1].forms).sort((a, b) => b[1] - a[1])[0][0];
      return { k: form, s: e[0], n: e[1].n, p: Math.round(e[1].n / total * 1000) / 10 };
    });
    const topWords = top(uni, 10), topPhrases = top(bi, 8);
    const primary = topWords[0]?.k || '';
    const primaryStem = topWords[0]?.s || '';
    const h1Text = lower([...document.querySelectorAll('h1')].map(e => e.textContent).join(' '));
    const headingTexts = [...document.querySelectorAll('h1,h2,h3,h4,h5,h6')].map(e => ({ l: Number(e.tagName.slice(1)), t: (e.textContent || '').trim().replace(/\s+/g, ' ').slice(0, 90) })).filter(h => h.t);
    const seenHeading = {}; let duplicateHeadings = 0;
    headingTexts.forEach(h => { const k = h.t.toLowerCase(); if (seenHeading[k]) duplicateHeadings++; seenHeading[k] = true; });
    return {
      linkIntel: {
        internalTotal: internal.length,
        internalUnique: internalTargets.length,
        selfLinks: internal.filter(e => e.u === pageKey).length,
        internalNofollow: internal.filter(e => e.nf).length,
        internalEmptyAnchors: internal.filter(e => !e.t).length,
        internalGenericAnchors: internal.filter(e => /^(click here|here|read more|learn more|more|lire la suite|en savoir plus|cliquez ici|ici)$/i.test(e.t)).length,
        internalQueryLinks: internal.filter(e => e.q).length,
        internalAvgDepth: internal.length ? Math.round(internal.reduce((n, e) => n + e.d, 0) / internal.length * 10) / 10 : 0,
        linksHome: internal.some(e => e.d === 0),
        regions: regions,
        topTargets: internalTargets.slice(0, 8),
        breadcrumb: !!document.querySelector('[aria-label*="breadcrumb" i],[class*="breadcrumb" i],[itemtype*="BreadcrumbList"]') || [...document.querySelectorAll('script[type="application/ld+json"]')].some(s => /BreadcrumbList/.test(s.textContent)),
        externalTotal: external.length,
        externalDomains: externalDomains.length,
        externalFollowed: external.filter(e => !e.nf && !e.sp && !e.ugc).length,
        externalNofollow: external.filter(e => e.nf).length,
        externalSponsored: external.filter(e => e.sp).length,
        externalUgc: external.filter(e => e.ugc).length,
        topDomains: externalDomains.slice(0, 8),
        host: host
      },
      keywordIntel: {
        totalWords: words.length,
        metaKeywords: document.querySelector('meta[name="keywords" i]')?.content?.trim() || '',
        topWords: topWords,
        topPhrases: topPhrases,
        primary: primary,
        inTitle: !!primary && stemSet(document.title).has(primaryStem),
        inH1: !!primary && stemSet(h1Text).has(primaryStem),
        inDescription: !!primary && stemSet(document.querySelector('meta[name="description" i]')?.content).has(primaryStem),
        inUrl: !!primary && stemSet(decodeURIComponent(location.pathname).replace(/[\/_.-]+/g, ' ')).has(primaryStem),
        inFirst100: !!primary && new Set(words.slice(0, 100).map(stem)).has(primaryStem),
        stuffed: words.length >= 100 && topWords.length > 0 && topWords[0].p > 4.5
      },
      outline: headingTexts.slice(0, 60),
      outlineTotal: headingTexts.length,
      duplicateHeadings: duplicateHeadings,
      firstHeadingIsH1: headingTexts.length > 0 && headingTexts[0].l === 1
    };
  })();
  // Network-backed checks (robots.txt, sitemap, headers, broken links), web vitals and loading hints.
  const extras = await (async () => {
    const vh = window.innerHeight || 800;
    const isWeb = /^https?:$/.test(location.protocol);
    const fetchT = async (url, opts, ms) => {
      const c = new AbortController(); const t = setTimeout(() => c.abort(), ms || 6000);
      try { return await fetch(url, Object.assign({ signal: c.signal, credentials: 'omit', cache: 'no-store' }, opts || {})); } catch (_) { return null; } finally { clearTimeout(t); }
    };
    const res = performance.getEntriesByType('resource');
    const sizeKB = u => { const e = res.find(r => r.name === u); return e ? Math.round((e.transferSize || e.encodedBodySize || 0) / 102.4) / 10 : null; };
    const shortURL = u => { try { const x = new URL(u, location.href); return (x.hostname === location.hostname ? '' : x.hostname) + x.pathname + x.search; } catch (_) { return u; } };
    const topOf = el => el.getBoundingClientRect().top + window.scrollY;
    const visible = el => { const r = el.getBoundingClientRect(); return r.width >= 50 && r.height >= 50; };

    const vitals = await (async () => {
      const out = { fcp: null, ttfb: null, lcp: null, cls: null, lcpTag: '', supported: [] };
      try { const nav = performance.getEntriesByType('navigation')[0]; if (nav) out.ttfb = Math.round(nav.responseStart); } catch (_) {}
      try { const fcp = performance.getEntriesByType('paint').find(p => p.name === 'first-contentful-paint'); if (fcp) out.fcp = Math.round(fcp.startTime); } catch (_) {}
      const supported = (window.PerformanceObserver && PerformanceObserver.supportedEntryTypes) ? [...PerformanceObserver.supportedEntryTypes] : [];
      out.supported = supported;
      const observe = (type, fn) => new Promise(resolve => {
        if (supported.indexOf(type) < 0) return resolve();
        try { const po = new PerformanceObserver(l => fn(l.getEntries())); po.observe({ type: type, buffered: true }); setTimeout(() => { try { po.disconnect(); } catch (_) {} resolve(); }, 400); } catch (_) { resolve(); }
      });
      await Promise.all([
        observe('largest-contentful-paint', es => { const e = es[es.length - 1]; if (e) { out.lcp = Math.round(e.startTime); out.lcpTag = ((e.element && e.element.tagName) || '').toLowerCase(); } }),
        observe('layout-shift', es => { out.cls = (out.cls || 0) + es.filter(e => !e.hadRecentInput).reduce((n, e) => n + e.value, 0); })
      ]);
      if (supported.indexOf('layout-shift') >= 0 && out.cls === null) out.cls = 0;
      if (out.cls !== null) out.cls = Math.round(out.cls * 1000) / 1000;
      return out;
    })();

    const hints = (() => {
      const imgs = [...document.images].filter(visible);
      const belowEager = imgs.filter(i => i.loading !== 'lazy' && topOf(i) > vh * 1.25);
      const aboveLazy = imgs.filter(i => i.loading === 'lazy' && topOf(i) < vh);
      const iframes = [...document.querySelectorAll('iframe')].filter(f => f.getBoundingClientRect().width > 0 && f.loading !== 'lazy' && topOf(f) > vh * 1.25);
      const videos = [...document.querySelectorAll('video')].filter(v => v.preload !== 'none' && !v.autoplay && topOf(v) > vh * 1.25);
      const sample = list => list.slice(0, 8).map(e => shortURL(e.currentSrc || e.src || e.getAttribute('src') || ''));
      const scripts = [...document.querySelectorAll('head script[src]')].filter(s => !s.async && !s.defer && s.type !== 'module').map(s => ({ u: shortURL(s.src), kb: sizeKB(s.src) }));
      const css = [...document.querySelectorAll('head link[rel~="stylesheet"]')].filter(l => { const m = (l.media || 'all').trim().toLowerCase(); return !l.disabled && (m === '' || m === 'all' || m === 'screen'); }).map(l => ({ u: shortURL(l.href), kb: sizeKB(l.href) }));
      const nav = performance.getEntriesByType('navigation')[0];
      let compressed = null;
      if (nav && nav.decodedBodySize > 8192) compressed = nav.encodedBodySize < nav.decodedBodySize * 0.95;
      return {
        imagesChecked: imgs.length, lazyTotal: imgs.filter(i => i.loading === 'lazy').length,
        belowEager: belowEager.length, belowEagerSample: sample(belowEager),
        aboveLazy: aboveLazy.length, aboveLazySample: sample(aboveLazy),
        iframesEager: iframes.length, videosEager: videos.length,
        blockingScripts: scripts.slice(0, 12), blockingCSS: css.slice(0, 12), blockingCSSCount: css.length,
        htmlKB: nav ? Math.round(nav.decodedBodySize / 102.4) / 10 : null, compressed: compressed
      };
    })();

    if (!isWeb) return { vitals: vitals, hints: hints, net: false };

    const origin = location.origin;
    const headersTask = (async () => {
      const r = await fetchT(location.href, { method: 'GET' }, 8000);
      if (!r) return null;
      const g = n => r.headers.get(n) || '';
      return { status: r.status, finalURL: r.url, redirected: r.redirected, csp: !!g('content-security-policy'), hsts: !!g('strict-transport-security'), nosniff: /nosniff/i.test(g('x-content-type-options')), referrer: !!g('referrer-policy'), frame: !!g('x-frame-options') || /frame-ancestors/i.test(g('content-security-policy')), cache: g('cache-control'), xrobots: g('x-robots-tag'), noindexHeader: /noindex/i.test(g('x-robots-tag')), encoding: g('content-encoding'), server: g('server') };
    })();

    const robotsTask = (async () => {
      const r = await fetchT(origin + '/robots.txt');
      if (!r) return { state: 'error', sitemaps: [] };
      const text = r.ok ? await r.text() : '';
      if (!r.ok || /html/i.test(r.headers.get('content-type') || '') || /<html/i.test(text.slice(0, 300))) return { state: 'missing', status: r.status, sitemaps: [] };
      const lines = text.split(/\r?\n/).map(l => l.replace(/#.*$/, '').trim()).filter(Boolean);
      const sitemaps = lines.filter(l => /^sitemap:/i.test(l)).map(l => l.replace(/^sitemap:\s*/i, ''));
      const groups = []; let cur = null, lastUA = false;
      lines.forEach(l => {
        const m = l.match(/^([A-Za-z-]+)\s*:\s*(.*)$/); if (!m) return;
        const k = m[1].toLowerCase(), v = m[2].trim();
        if (k === 'user-agent') { if (!cur || !lastUA) { cur = { agents: [], rules: [] }; groups.push(cur); } cur.agents.push(v.toLowerCase()); lastUA = true; }
        else if (k === 'allow' || k === 'disallow') { if (cur) cur.rules.push([k, v]); lastUA = false; }
        else lastUA = false;
      });
      const toRx = pat => { const end = pat.endsWith('$'); const p = end ? pat.slice(0, -1) : pat; return new RegExp('^' + p.replace(/[.+?^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*') + (end ? '$' : '')); };
      const path = location.pathname + location.search;
      const verdict = gs => {
        let best = null;
        gs.forEach(g => g.rules.forEach(rule => {
          const k = rule[0], v = rule[1]; if (!v) return;
          let rx; try { rx = toRx(v); } catch (_) { return; }
          if (rx.test(path) && (!best || v.length > best.len || (v.length === best.len && k === 'allow'))) best = { k: k, len: v.length, v: v };
        }));
        return best && best.k === 'disallow' ? best.v : '';
      };
      const star = groups.filter(g => g.agents.indexOf('*') >= 0);
      const aiBots = ['gptbot', 'chatgpt-user', 'claudebot', 'claude-web', 'anthropic-ai', 'perplexitybot', 'google-extended', 'ccbot', 'bytespider', 'applebot-extended'];
      const ai = aiBots.filter(b => groups.some(g => g.agents.indexOf(b) >= 0)).map(b => ({ b: b, blocked: !!verdict(groups.filter(g => g.agents.indexOf(b) >= 0)) }));
      return { state: 'ok', sitemaps: sitemaps, groups: groups.length, blockedBy: verdict(star), ai: ai, sizeKB: Math.round(text.length / 102.4) / 10 };
    })();

    const sitemapTask = robotsTask.then(async robots => {
      const declared = robots.sitemaps || [];
      const candidates = declared.length ? declared.slice(0, 2) : [origin + '/sitemap.xml'];
      let unreadable = false;
      for (const u of candidates) {
        const r = await fetchT(u, {}, 8000);
        if (!r || !r.ok) { if (declared.length) unreadable = true; continue; }
        const text = await r.text();
        if (!/<(urlset|sitemapindex)/i.test(text)) continue;
        const locs = [...text.matchAll(/<loc>\s*([^<\s]+)\s*<\/loc>/gi)].map(m => m[1]);
        const isIndex = /<sitemapindex/i.test(text);
        const norm = s => { try { const x = new URL(s, location.href); return x.origin + x.pathname.replace(/\/$/, ''); } catch (_) { return s; } };
        const me = norm(location.href);
        return { found: true, url: shortURL(u), index: isIndex, count: locs.length, includesPage: isIndex ? null : locs.some(l => norm(l) === me), declared: declared.length > 0 };
      }
      return { found: false, declared: declared.length > 0, unreadable: unreadable };
    });

    const brokenTask = (async () => {
      const seen = new Set(), targets = [], here = location.href.split('#')[0];
      document.querySelectorAll('a[href]').forEach(a => {
        const raw = a.getAttribute('href') || '';
        if (!raw || raw.charAt(0) === '#' || /^(javascript:|mailto:|tel:|sms:|data:)/i.test(raw)) return;
        let u; try { u = new URL(a.href, location.href); } catch (_) { return; }
        if (u.origin !== origin) return;
        u.hash = ''; const k = u.href;
        if (seen.has(k) || k === here) return;
        seen.add(k); targets.push(k);
      });
      const sample = targets.slice(0, 40), results = []; let next = 0;
      const worker = async () => {
        while (next < sample.length) {
          const u = sample[next++];
          let r = await fetchT(u, { method: 'HEAD' }, 6000);
          if (r && (r.status === 405 || r.status === 501 || r.status === 403)) r = await fetchT(u, { method: 'GET' }, 6000);
          results.push({ u: shortURL(u), s: r ? r.status : 0, red: !!(r && r.redirected && r.status < 400), to: r && r.redirected ? shortURL(r.url) : '' });
        }
      };
      await Promise.all(Array.from({ length: 6 }, worker));
      const bad = results.filter(x => x.s >= 400), dead = results.filter(x => x.s === 0), red = results.filter(x => x.red);
      return { total: targets.length, checked: sample.length, brokenCount: bad.length, unreachableCount: dead.length, redirectCount: red.length, broken: bad.slice(0, 20), unreachable: dead.slice(0, 10), redirects: red.slice(0, 12) };
    })();

    const settled = await Promise.race([
      Promise.all([headersTask, robotsTask, sitemapTask, brokenTask]),
      new Promise(r => setTimeout(() => r(null), 25000))
    ]);
    if (!settled) return { vitals: vitals, hints: hints, net: false, timedOut: true };
    return { vitals: vitals, hints: hints, net: true, headers: settled[0], robots: settled[1], sitemap: settled[2], broken: settled[3] };
  })();
  return JSON.stringify({
  ...seoIntel,
  url: location.href,
  title: document.title || '',
  description: document.querySelector('meta[name="description" i]')?.content?.trim() || '',
  canonical: document.querySelector('link[rel="canonical" i]')?.href || '',
  robots: document.querySelector('meta[name="robots" i]')?.content || '',
  viewport: document.querySelector('meta[name="viewport" i]')?.content || '',
  lang: document.documentElement.lang || '',
  charset: document.characterSet || '',
  https: location.protocol === 'https:',
  noindex: /(?:^|[,\s])noindex(?:[,\s]|$)/i.test(document.querySelector('meta[name="robots" i]')?.content || ''),
  h1: [...document.querySelectorAll('h1')].map(e => e.textContent.trim()).filter(Boolean),
  headings: [...document.querySelectorAll('h1,h2,h3,h4,h5,h6')].map(e => Number(e.tagName.slice(1))),
  images: document.images.length,
  missingAlt: [...document.images].filter(i => !i.hasAttribute('alt') || !i.alt.trim()).length,
  missingDimensions: [...document.images].filter(i => !i.hasAttribute('width') || !i.hasAttribute('height')).length,
  lazyImages: [...document.images].filter(i => i.loading === 'lazy').length,
  links: document.links.length,
  emptyLinks: [...document.links].filter(a => !(a.textContent || '').trim() && !a.getAttribute('aria-label') && !a.querySelector('img[alt]')).length,
  genericLinks: [...document.links].filter(a => /^(click here|here|read more|learn more)$/i.test((a.textContent || '').trim())).length,
  structuredData: document.querySelectorAll('script[type="application/ld+json"]').length,
  invalidStructuredData: [...document.querySelectorAll('script[type="application/ld+json"]')].filter(s => { try { JSON.parse(s.textContent); return false } catch (_) { return true } }).length,
  openGraph: !!document.querySelector('meta[property="og:title"]') && !!document.querySelector('meta[property="og:description"]'),
  twitterCard: !!document.querySelector('meta[name="twitter:card"]'),
  favicon: !!document.querySelector('link[rel~="icon"]'),
  hreflang: document.querySelectorAll('link[rel="alternate"][hreflang]').length,
  formsWithoutLabels: [...document.querySelectorAll('input:not([type="hidden"]),select,textarea')].filter(e => !e.labels?.length && !e.getAttribute('aria-label') && !e.getAttribute('aria-labelledby')).length,
  duplicateIds: (() => { const ids=[...document.querySelectorAll('[id]')].map(e=>e.id).filter(Boolean); return ids.length-new Set(ids).size })(),
  blockingScripts: [...document.querySelectorAll('head script[src]')].filter(s => !s.async && !s.defer && s.type !== 'module').length,
  mixedContent: [...document.querySelectorAll('[src],[href]')].filter(e => location.protocol === 'https:' && (/^http:\/\//i.test(e.getAttribute('src') || '') || /^http:\/\//i.test(e.getAttribute('href') || ''))).length,
  unsafeBlankLinks: [...document.querySelectorAll('a[target="_blank"]')].filter(a => !/noopener|noreferrer/i.test(a.rel || '')).length,
  buttonsWithoutNames: [...document.querySelectorAll('button,[role="button"]')].filter(e => !(e.textContent || '').trim() && !e.getAttribute('aria-label') && !e.getAttribute('aria-labelledby') && !e.getAttribute('title')).length,
  unnamedInteractiveElements: [...document.querySelectorAll('button,a[href],input:not([type="hidden"]),select,textarea,[role="button"],[role="link"],[role="menuitem"]')].filter(e => !(e.textContent || '').trim() && !e.getAttribute('aria-label') && !e.getAttribute('aria-labelledby') && !e.getAttribute('title') && !(e.labels && e.labels.length) && !e.querySelector('img[alt]:not([alt=""])')).length,
  iframesWithoutTitles: [...document.querySelectorAll('iframe')].filter(e => !e.getAttribute('title')).length,
  videosWithoutCaptions: [...document.querySelectorAll('video')].filter(v => !v.querySelector('track[kind="captions"],track[kind="subtitles"]')).length,
  dialogsWithoutNames: [...document.querySelectorAll('dialog,[role="dialog"],[role="alertdialog"]')].filter(e => !e.getAttribute('aria-label') && !e.getAttribute('aria-labelledby') && !e.querySelector('h1,h2,h3')).length,
  navigationCount: document.querySelectorAll('nav,[role="navigation"]').length,
  unnamedNavigation: [...document.querySelectorAll('nav,[role="navigation"]')].filter(e => !e.getAttribute('aria-label') && !e.getAttribute('aria-labelledby')).length,
  mainCount: document.querySelectorAll('main,[role="main"]').length,
  tablesWithoutHeaders: [...document.querySelectorAll('table')].filter(t => !t.querySelector('th')).length,
  contentEditableWithoutLabel: [...document.querySelectorAll('[contenteditable="true"]')].filter(e => !e.getAttribute('aria-label') && !e.getAttribute('aria-labelledby')).length,
  skipLinks: [...document.querySelectorAll('a[href^="#"]')].filter(a => /skip/i.test((a.textContent || '') + ' ' + (a.getAttribute('aria-label') || ''))).length,
  passwordFormsGet: [...document.querySelectorAll('form')].filter(f => f.querySelector('input[type="password"]') && (f.method || 'get').toLowerCase() === 'get').length,
  missingAutocomplete: [...document.querySelectorAll('input[type="email"],input[type="password"],input[name*="name" i]')].filter(e => !e.autocomplete).length,
  deprecatedElements: document.querySelectorAll('font,center,marquee,frameset,frame').length,
  metaRefresh: !!document.querySelector('meta[http-equiv="refresh" i]'),
  inlineStyles: document.querySelectorAll('[style]').length,
  landmarks: document.querySelectorAll('main,nav,header,footer,aside,[role="main"],[role="navigation"]').length,
  ...a11yExtras,
  extras: extras,
  wordCount: (document.body?.innerText || '').trim().split(/\s+/).filter(Boolean).length,
  cookieCount: document.cookie ? document.cookie.split(';').length : 0,
  localStorageKeys: (() => { try { return localStorage.length } catch (_) { return -1 } })(),
  sessionStorageKeys: (() => { try { return sessionStorage.length } catch (_) { return -1 } })(),
  thirdPartyResources: performance.getEntriesByType('resource').filter(e => { try { return new URL(e.name).hostname !== location.hostname } catch (_) { return false } }).length,
  thirdPartyDomains: [...new Set(performance.getEntriesByType('resource').map(e => { try { const h=new URL(e.name).hostname; return h !== location.hostname ? h : '' } catch (_) { return '' } }).filter(Boolean))].length,
  trackingResources: trackerHits.length,
  thirdPartyHosts: (() => {
    const counts = {};
    performance.getEntriesByType('resource').forEach(e => { try { const h = new URL(e.name).hostname; if (h && h !== location.hostname) { (counts[h] = counts[h] || { n: 0, u: e.name }).n++; } } catch (_) {} });
    return Object.keys(counts).map(h => {
      const v = trackerScan.vendorFor(h) || trackerScan.vendorFor(counts[h].u);
      if (v) return { h: h, n: counts[h].n, v: v, p: trackerScan.purposeOf(v), t: 'tracker' };
      const i = trackerScan.infraFor(h) || trackerScan.infraFor(counts[h].u);
      if (i) return { h: h, n: counts[h].n, v: i.name, p: i.purpose, t: 'service' };
      if (trackerScan.sameSite(h)) return { h: h, n: counts[h].n, v: 'Same site', p: 'First-party subdomain (' + location.hostname.split('.').slice(-2).join('.') + '): the site\'s own assets or API', t: 'first-party' };
      return { h: h, n: counts[h].n, v: '', p: '', t: 'unknown' };
    }).sort((a, b) => b.n - a.n).slice(0, 60);
  })(),
  resourceBreakdown: (() => {
    const out = {};
    const kind = e => {
      const u = String(e.name).split('?')[0].toLowerCase(), t = e.initiatorType;
      if (/\.(woff2?|ttf|otf|eot)$/.test(u)) return 'Fonts';
      if (t === 'img' || t === 'image' || /\.(png|jpe?g|gif|webp|avif|svg|ico)$/.test(u)) return 'Images';
      if (t === 'script' || /\.m?js$/.test(u)) return 'Scripts';
      if (t === 'css' || /\.css$/.test(u)) return 'CSS';
      if (t === 'xmlhttprequest' || t === 'fetch' || t === 'beacon') return 'Data';
      if (t === 'video' || t === 'audio' || /\.(mp4|webm|mp3|m3u8)$/.test(u)) return 'Media';
      return 'Other';
    };
    performance.getEntriesByType('resource').forEach(e => { const o = out[kind(e)] || (out[kind(e)] = { n: 0, kb: 0 }); o.n++; o.kb += (e.transferSize || e.encodedBodySize || 0) / 1024; });
    const nav = performance.getEntriesByType('navigation')[0];
    if (nav) out.HTML = { n: 1, kb: (nav.transferSize || nav.encodedBodySize || 0) / 1024 };
    Object.keys(out).forEach(k => { out[k].kb = Math.round(out[k].kb * 10) / 10; });
    return out;
  })(),
  domNodes: document.getElementsByTagName('*').length,
  resources: performance.getEntriesByType('resource').length,
  transferKB: Math.round(performance.getEntriesByType('resource').reduce((n,e)=>n+(e.transferSize||0),0)/1024),
  loadMS: Math.round(performance.getEntriesByType('navigation')[0]?.loadEventEnd || 0),
  trackers: trackerHits
  });
})()