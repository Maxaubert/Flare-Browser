//! `page-ground` (Max, 2026-12-28: a site was black text on black): a page with no background of its own is on white in
//! the dark look too, unless it says that it is a dark one.

use serde_json::json;

use crate::tabs::{WAIT, front_title, start_with_settings};
use crate::{Ctx, Run};

/// The colour of the page's own picture, right of its middle and far below its words.
fn ground(run: &mut Run) -> Result<[u64; 3], String> {
    let shot = run.cdp("Page.captureScreenshot", &json!({"format": "png"}))?;
    let data = shot["data"].as_str().ok_or("no picture of the page")?;
    run.script(
        false,
        &format!("window.fbShot = new Image(); fbShot.src = 'data:image/png;base64,{data}'; 1"),
    )?;
    let t0 = std::time::Instant::now();
    loop {
        let v = run.script(
            false,
            "(() => { if (!fbShot.complete || !fbShot.naturalWidth) return null; const c = document.createElement('canvas'); \
             c.width = c.height = 1; const g = c.getContext('2d'); \
             g.drawImage(fbShot, -Math.floor(fbShot.naturalWidth * .6), -Math.floor(fbShot.naturalHeight * .8)); \
             return [...g.getImageData(0, 0, 1, 1).data].slice(0, 3); })()",
        )?;
        if let Some(a) = v.as_array() {
            let at = |n: usize| a.get(n).and_then(|v| v.as_u64()).unwrap_or(999);
            return Ok([at(0), at(1), at(2)]);
        }
        if t0.elapsed() > WAIT {
            return Err("the picture of the page cannot be read".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

pub fn ground_of_pages(ctx: &Ctx) -> Result<(), String> {
    let mut run = start_with_settings(ctx, "/bare", "fb-e2e bare", json!({"appearance": "oled"}))?;
    let g = ground(&mut run)?;
    println!("  no background: {g:?}");
    if g != [255; 3] {
        return Err(format!("a page with no background is on {g:?}"));
    }
    for (path, title) in [("bare-dark", "fb-e2e bare dark"), ("bare", "fb-e2e bare")] {
        run.cmd(json!({"do": "address", "text": format!("{}/{path}", ctx.base)}))?;
        run.wait_for(title, WAIT, |s| {
            front_title(s, title) && s["loading"] != true
        })?;
        let g = ground(&mut run)?;
        println!("  {path}: {g:?}");
        if (path == "bare-dark") != (g.iter().all(|c| *c < 60)) {
            return Err(format!("{path} is on {g:?}"));
        }
    }
    run.quit()
}
