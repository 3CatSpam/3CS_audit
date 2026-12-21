//! Offscreen WebKit page that loads the audited site privately (non-persistent data store,
//! like the browser's own audit worker) and runs the shared audit script in it.
//! Everything here must run on the main thread; GPUI's foreground tasks do.

use std::cell::RefCell;

use block2::RcBlock;
use futures::channel::oneshot;
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage, NSImageCompressionFactor};
use objc2_foundation::{NSDictionary, NSError, NSNumber, NSPoint, NSRect, NSSize, NSString, NSURL, NSURLRequest, NSURLRequestCachePolicy};
use objc2_web_kit::{WKContentWorld, WKSnapshotConfiguration, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore};

use crate::engine::AUDIT_SCRIPT;

/// Merges a `<frameset>` page's frames into one document (see the file).
const FRAMES_JS: &str = include_str!("../assets/frames.js");

pub struct Worker {
    view: Retained<WKWebView>,
}

impl Worker {
    /// Let late layout, fonts and vitals settle after load before measuring.
    pub const SETTLE_MS: u64 = 700;

    /// Starts loading `url` in a fresh, private 1280×800 page.
    pub fn load(url: &str) -> Result<Self, String> {
        let mtm = MainThreadMarker::new().ok_or("WebKit must be driven from the main thread")?;
        let nsurl = NSURL::URLWithString(&NSString::from_str(url)).ok_or_else(|| tf!("Not a valid address: {url}", "Adresse invalide : {url}"))?;
        unsafe {
            let config = WKWebViewConfiguration::new(mtm);
            config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1280.0, 800.0));
            let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config);
            if nsurl.isFileURL() {
                let dir = nsurl.URLByDeletingLastPathComponent().unwrap_or_else(|| nsurl.clone());
                view.loadFileURL_allowingReadAccessToURL(&nsurl, &dir);
            } else {
                let request = NSURLRequest::requestWithURL_cachePolicy_timeoutInterval(
                    &nsurl,
                    NSURLRequestCachePolicy::UseProtocolCachePolicy,
                    30.0,
                );
                view.loadRequest(&request);
            }
            Ok(Self { view })
        }
    }

    pub fn is_loading(&self) -> bool {
        unsafe { self.view.isLoading() }
    }

    pub fn progress(&self) -> f64 {
        unsafe { self.view.estimatedProgress() }
    }

    /// Runs the audit script; resolves to its JSON string.
    pub fn run_audit(&self) -> oneshot::Receiver<Result<String, String>> {
        // The browser's audit script stays as it is; the JSON-LD details are added next to it.
        // Framesets are merged into one page first. That repaints the page, so paint timings
        // taken afterwards would be ours, not the site's: they are dropped. WebKit gives a
        // TTFB of 0 when it doesn't know it.
        self.call_async(&format!(
            "const __f = await {FRAMES_JS}; const __r = await {AUDIT_SCRIPT}; let __a; try {{ __a = JSON.parse(__r); }} catch (e) {{ return __r; }} \
             try {{ __a.jsonLd = {}; }} catch (e) {{}} \
             const v = (__a.extras || {{}}).vitals; if (v && !v.ttfb) v.ttfb = null; \
             if (__f) {{ __a.frameset = __f; __a.deprecatedElements += __f.tags; \
               if (v) {{ v.fcp = v.lcp = v.cls = null; v.lcpTag = ''; }} }} \
             return JSON.stringify(__a);",
            crate::jsonld::COLLECT_JS
        ))
    }

    /// Scrolls the audit script's `index`-th flagged element to the middle of the page and
    /// returns its box and the viewport, in CSS px: `[x, y, w, h, viewport w, viewport h]`.
    pub fn issue_box(&self, index: usize) -> oneshot::Receiver<Result<String, String>> {
        self.call_async(&format!(
            "const el = (window.__3csA11yTargets || [])[{index}]; if (!el || !el.isConnected) return 'null'; \
             el.scrollIntoView({{ block: 'center', inline: 'nearest', behavior: 'instant' }}); \
             const r = el.getBoundingClientRect(); return JSON.stringify([r.left, r.top, r.width, r.height, innerWidth, innerHeight]);"
        ))
    }

    /// A JPEG of `rect` (view points; the page isn't zoomed) once WebKit has painted it.
    pub fn snapshot_jpeg(&self, rect: [f64; 4]) -> oneshot::Receiver<Option<Vec<u8>>> {
        let (tx, rx) = oneshot::channel();
        let Some(mtm) = MainThreadMarker::new() else {
            let _ = tx.send(None);
            return rx;
        };
        let tx = RefCell::new(Some(tx));
        let block = RcBlock::new(move |image: *mut NSImage, _: *mut NSError| {
            if let Some(tx) = tx.borrow_mut().take() {
                let _ = tx.send(unsafe { image.as_ref() }.and_then(jpeg));
            }
        });
        unsafe {
            let config = WKSnapshotConfiguration::new(mtm);
            config.setRect(NSRect::new(NSPoint::new(rect[0], rect[1]), NSSize::new(rect[2], rect[3])));
            config.setAfterScreenUpdates(true);
            self.view.takeSnapshotWithConfiguration_completionHandler(Some(&config), &block);
        }
        rx
    }

    /// `callAsyncJavaScript` with a string result.
    pub fn call_async(&self, body: &str) -> oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let tx = RefCell::new(Some(tx));
        let block = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
            let Some(tx) = tx.borrow_mut().take() else { return };
            let outcome = if let Some(error) = unsafe { error.as_ref() } {
                Err(error.localizedDescription().to_string())
            } else {
                match unsafe { result.as_ref() }.and_then(|r| r.downcast_ref::<NSString>()) {
                    Some(text) => Ok(text.to_string()),
                    None => Err(t!("The page did not return readable audit results.", "La page n'a pas renvoyé de résultats d'audit lisibles.").into()),
                }
            };
            let _ = tx.send(outcome);
        });
        let Some(mtm) = MainThreadMarker::new() else {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(Err("WebKit must be driven from the main thread".into()));
            return rx;
        };
        unsafe {
            self.view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                &NSString::from_str(body),
                None,
                None,
                &WKContentWorld::pageWorld(mtm),
                Some(&block),
            );
        }
        rx
    }
}

fn jpeg(image: &NSImage) -> Option<Vec<u8>> {
    let tiff = image.TIFFRepresentation()?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
    let quality = NSNumber::new_f64(0.72);
    let props = NSDictionary::from_slices(&[unsafe { NSImageCompressionFactor }], &[quality.as_ref() as &AnyObject]);
    let data = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::JPEG, &props) }?;
    Some(data.to_vec())
}

impl Drop for Worker {
    fn drop(&mut self) {
        unsafe { self.view.stopLoading() };
    }
}
