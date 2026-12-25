//! What plays: the card in the sidebar and the floating video (docs/now-playing.md).
//!
//! - `media-none`: pages with no sound, a silent video among them, are never asked anything and there is no card.
//! - `media-card` (and `-light`): a page that sounds gets the card after a few seconds; its buttons play, pause and skip
//!   the page's own player, its title goes to the tab, and closing the tab takes it away.
//! - `media-float-dry`: Alt+V means the front page's video, and off the hidden desktop nothing floats on the screen.
//! - `media-float` (hidden desktop only, the engine's window is on top of all others): a silent video floats while its
//!   tab is behind and never sleeps, a video floats out of a page that is behind, its small window can be closed, and it
//!   goes with its tab. A video in a frame of the same site floats too, one out of full screen ends that, and a page
//!   without one is told of.
//! - `media-float-click` (hidden desktop only): a page that takes the click lent to float its video opens no tab with it.
//!
//! The tabs that sound are muted first, so the tests make no sound.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};
use windows_sys::core::BOOL;

use crate::pages::shots_dir;
use crate::tabs::{WAIT, check, front_title, open_tab, start, start_with_settings, tabs};
use crate::{Ctx, Run, check_park, rooms};

/// The tab menu's Mute.
const MUTE: i32 = 12;
/// The card's buttons (`shell::MediaAct::of_index`).
const TOGGLE: i32 = 0;
const FORWARD: i32 = 2;
const JUMP: i32 = 3;
const FLOAT: i32 = 4;
/// The title of the engine's small window.
const SMALL: &str = "Picture in picture";
const SONG: &str = "fb-e2e media";

fn card_of(s: &Value) -> &Value {
    &s["media"]["card"]
}

/// The engine's small windows of this run's processes.
fn small_windows(run: &Run) -> Result<Vec<isize>, String> {
    struct Found {
        pids: Vec<u32>,
        out: Vec<isize>,
    }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        // SAFETY: `l` is the address of the struct below, alive for the whole EnumWindows call.
        let found = unsafe { &mut *(l as *mut Found) };
        let (mut pid, mut text) = (0, [0u16; 64]);
        // SAFETY: only reads the window; both places outlive the calls.
        let (seen, n) = unsafe {
            GetWindowThreadProcessId(h, &raw mut pid);
            (
                IsWindowVisible(h) != 0,
                GetWindowTextW(h, text.as_mut_ptr(), 64),
            )
        };
        let title = String::from_utf16_lossy(&text[..usize::try_from(n).unwrap_or(0)]);
        if seen && found.pids.contains(&pid) && title == SMALL {
            found.out.push(h as isize);
        }
        1
    }
    let mut found = Found {
        pids: run.job_pids()?,
        out: Vec::new(),
    };
    // SAFETY: the callback runs only inside the call, which `found` outlives.
    unsafe { EnumWindows(Some(each), (&raw mut found) as LPARAM) };
    Ok(found.out)
}

/// Waits for `n` small windows.
fn wait_small(run: &Run, n: usize, what: &str) -> Result<Vec<isize>, String> {
    let t0 = Instant::now();
    loop {
        let now = small_windows(run)?;
        if now.len() == n {
            return Ok(now);
        }
        if t0.elapsed() > WAIT {
            return Err(format!("{what}: {} small windows, not {n}", now.len()));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Runs `js` in the page as if from a click there (sound starts only so).
fn clicked(run: &mut Run, js: &str) -> Result<(), String> {
    let v = run.cdp(
        "Runtime.evaluate",
        &json!({"expression": js, "awaitPromise": true, "userGesture": true}),
    )?;
    if v["exceptionDetails"].is_null() {
        Ok(())
    } else {
        Err(format!("{js}: {}", v["exceptionDetails"]))
    }
}

fn mute(run: &mut Run, index: usize) -> Result<(), String> {
    run.cmd(json!({"do": "menu", "index": index}))?;
    run.cmd(json!({"do": "menu-pick", "item": MUTE}))?;
    run.wait_for("the tab muted", WAIT, |s| {
        tabs(s)[index]["probe"]["muted"] == true
    })?;
    Ok(())
}

fn press(run: &mut Run, button: i32) -> Result<Value, String> {
    run.cmd(json!({"do": "media", "action": button}))
}

/// The window says that no video can float.
fn says_none(s: &Value) -> bool {
    s["full"]["banner"]["text"] == "No video here can float"
}

pub fn none(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    open_tab(&mut run, ctx, "/video", "fb-e2e video")?;
    std::thread::sleep(Duration::from_secs(5));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        s["media"]["asks"] == 0 && card_of(&s).is_null() && s["layout"]["now_h"] == 0.0,
        &format!("nothing is asked and no room taken ({})", s["media"]),
        &s,
    )?;
    run.quit()
}

pub fn card(ctx: &Ctx) -> Result<(), String> {
    card_in(ctx, "dark")
}

pub fn card_light(ctx: &Ctx) -> Result<(), String> {
    card_in(ctx, "light")
}

fn card_in(ctx: &Ctx, tone: &str) -> Result<(), String> {
    let mut run =
        start_with_settings(ctx, "/page-a", "fb-e2e page a", json!({"appearance": tone}))?;
    let s = open_tab(&mut run, ctx, "/media", SONG)?;
    check_park(&s)?;
    mute(&mut run, 1)?;
    // A page that says of every element whatever is asked: it cannot make its player float for the app.
    run.script(false, "Element.prototype.matches = () => true")?;
    clicked(&mut run, "a.play()")?;
    let heard = |s: &Value| tabs(s)[1]["audio"] == true;
    if run.wait_for("the sound", WAIT, heard).is_err() {
        let v = run.script(false, "[a.paused, a.currentTime]")?;
        check(v[0] == false, "it plays", &Value::Null)?;
        println!("  the engine hears no sound here (no sound device?): the card was not checked");
        return run.quit();
    }
    let s = run.wait_for("the card with its buttons", WAIT, |s| {
        card_of(s)["controls"] == true
    })?;
    let c = card_of(&s);
    check(
        c["title"] == SONG
            && c["site"] == "127.0.0.1"
            && c["playing"] == true
            && c["skip"] == true
            && c["can_float"] == false
            && c["floating"] == false
            && s["layout"]["now_h"].as_f64().is_some_and(|h| h > 70.0),
        &format!("the song's card ({c})"),
        &s,
    )?;
    // The site's icon stays on the card while another room is in front.
    run.script(
        false,
        "const l = document.createElement('link'); l.rel = 'icon'; l.href = '/icon.png'; document.head.append(l); 1",
    )?;
    run.wait_for("the site's icon on the card", WAIT, |s| {
        card_of(s)["icon"] == true
    })?;
    run.cmd(json!({"do": "room-new"}))?;
    let s = rooms::go(&mut run, 1)?;
    check(
        card_of(&s)["title"] == SONG && card_of(&s)["icon"] == true,
        &format!("the card keeps its icon ({})", card_of(&s)),
        &s,
    )?;
    let path = shots_dir(ctx, &run)?.join(format!("media-card-room-{tone}.png"));
    run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    rooms::go(&mut run, 0)?;
    // Its buttons work on the page, which is behind by now.
    run.cmd(json!({"do": "pick", "index": 0}))?;
    press(&mut run, TOGGLE)?;
    let s = run.wait_for("the pause on the card", WAIT, |s| {
        card_of(s)["playing"] == false && tabs(s)[1]["audio"] == false
    })?;
    let path = shots_dir(ctx, &run)?.join(format!("media-card-{tone}.png"));
    run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    check(tabs(&s)[0]["active"] == true, "the front tab stays", &s)?;
    press(&mut run, JUMP)?;
    run.wait_for("the song's tab in front", WAIT, |s| front_title(s, SONG))?;
    let now = "[a.paused, a.currentTime]";
    let v = run.script(false, now)?;
    let before = v[1].as_f64().unwrap_or(-1.0);
    check(v[0] == true && before > 0.0, &format!("paused at {v}"), &s)?;
    press(&mut run, FORWARD)?;
    run.script_until(false, "ten seconds on", now, WAIT, |v| {
        v[1].as_f64()
            .is_some_and(|t| (t - before - 10.0).abs() < 0.5)
    })?;
    press(&mut run, TOGGLE)?;
    run.wait_for("it plays again", WAIT, |s| {
        card_of(s)["playing"] == true && tabs(s)[1]["audio"] == true
    })?;
    run.cmd(json!({"do": "close", "index": 1}))?;
    run.wait_for("no card", WAIT, |s| {
        card_of(s).is_null() && s["layout"]["now_h"] == 0.0
    })?;
    run.quit()
}

pub fn float_dry(ctx: &Ctx) -> Result<(), String> {
    if ctx.hidden_desktop {
        println!("  on the hidden desktop a video really floats: see media-float");
        return Ok(());
    }
    let mut run = start(ctx, "/video", "fb-e2e video")?;
    let s = run.key("alt+v")?;
    check(
        s["media"]["float_wanted"] == tabs(&s)[0]["id"] && s["media"]["asks"] == 0,
        &format!("Alt+V is about the front page's video ({})", s["media"]),
        &s,
    )?;
    std::thread::sleep(Duration::from_millis(700));
    let v = run.script(false, "document.pictureInPictureElement === null")?;
    check(v == true, "nothing floats in the page", &s)?;
    wait_small(&run, 0, "nothing on the screen")?;
    // The settings have no video: the window says so.
    run.key("ctrl+comma")?;
    run.key("alt+v")?;
    run.wait_for("the words", WAIT, says_none)?;
    run.quit()
}

pub fn float(ctx: &Ctx) -> Result<(), String> {
    let flags: Vec<std::ffi::OsString> = [
        "--e2e-focus",
        "--sleep-after-ms",
        "1000",
        "--discard-after-ms",
        "2500",
    ]
    .map(Into::into)
    .to_vec();
    let url = format!("{}/video", ctx.base);
    let mut run = Run::start_with(ctx, &url, &flags, |_| Ok(()))?;
    run.wait_for("the page", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e video")
    })?;
    let ready = "document.querySelector('video').readyState";
    run.script_until(false, "a picture", ready, WAIT, |v| v.as_i64() >= Some(1))?;
    // As Windows sends it to a page that has the keys.
    run.script(false, "document.body.tabIndex = 0; document.body.focus()")?;
    std::thread::sleep(Duration::from_millis(300));
    run.cmd(json!({"do": "os-key", "key": "alt+v"}))?;
    run.wait_for("the video floats", WAIT, |s| card_of(s)["floating"] == true)?;
    wait_small(&run, 1, "the video floats")?;
    // Behind another tab for far longer than a silent tab stays awake.
    open_tab(&mut run, ctx, "/page-a", "fb-e2e page a")?;
    std::thread::sleep(Duration::from_secs(6));
    let s = run.cmd(json!({"do": "noop"}))?;
    let t = &tabs(&s)[0];
    check(
        t["sleep"] == "awake" && t["guard"] == "audio" && card_of(&s)["floating"] == true,
        &format!("its tab stays awake ({} {})", t["sleep"], t["guard"]),
        &s,
    )?;
    wait_small(&run, 1, "it still floats")?;
    // The key again, from the other tab.
    let s = run.key("alt+v")?;
    check(tabs(&s)[1]["active"] == true, "the front tab stays", &s)?;
    wait_small(&run, 0, "back in its page")?;
    run.wait_for("its tab may sleep", WAIT, |s| {
        tabs(s)[0]["sleep"] != "awake"
    })?;
    // This page has no video, and no card is up.
    run.wait_for("no card", 2 * WAIT, |s| card_of(s).is_null())?;
    run.key("alt+v")?;
    run.wait_for("the words", WAIT, says_none)?;
    // Then one in a frame of its own site.
    run.script(
        false,
        "const f = document.createElement('iframe'); f.src = '/video'; document.body.append(f)",
    )?;
    let framed =
        "document.querySelector('iframe').contentDocument?.querySelector('video')?.readyState ?? 0";
    run.script_until(false, "the frame's picture", framed, WAIT, |v| {
        v.as_i64() >= Some(1)
    })?;
    run.key("alt+v")?;
    wait_small(&run, 1, "the frame's video floats")?;
    run.wait_for("its card", WAIT, |s| card_of(s)["floating"] == true)?;
    run.key("alt+v")?;
    wait_small(&run, 0, "back in its frame")?;
    // A video with sound, floated out of a page that is behind.
    open_tab(&mut run, ctx, "/media", SONG)?;
    mute(&mut run, 2)?;
    clicked(&mut run, "film()")?;
    run.wait_for("the film's card", WAIT, |s| {
        let c = card_of(s);
        c["can_float"] == true && c["skip"] == false
    })?;
    // Out of full screen, which ends.
    clicked(&mut run, "v.requestFullscreen()")?;
    run.wait_for("full screen", WAIT, |s| s["full"]["on"] == true)?;
    run.key("alt+v")?;
    wait_small(&run, 1, "it floats out of full screen")?;
    run.wait_for("full screen over", WAIT, |s| s["full"]["on"] == false)?;
    run.key("alt+v")?;
    wait_small(&run, 0, "back again")?;
    run.wait_for("the card says that too", WAIT, |s| {
        card_of(s)["floating"] == false
    })?;
    run.cmd(json!({"do": "pick", "index": 1}))?;
    run.script(false, "document.querySelector('iframe').remove()")?;
    run.key("alt+v")?;
    let up = wait_small(&run, 1, "the film floats from behind")?;
    run.wait_for("the card says so", WAIT, |s| card_of(s)["floating"] == true)?;
    // The person closes the small window itself.
    // SAFETY: a message to a window of this run's own engine.
    unsafe { PostMessageW(up[0] as HWND, WM_CLOSE, 0, 0) };
    run.wait_for("the card knows", WAIT, |s| {
        let c = card_of(s);
        c["floating"] == false && c["can_float"] == true
    })?;
    press(&mut run, FLOAT)?;
    wait_small(&run, 1, "the card's button")?;
    run.cmd(json!({"do": "close", "index": 2}))?;
    wait_small(&run, 0, "gone with its tab")?;
    run.quit()
}

/// The page's video as an element of its own kind: the engine runs its callback when the app takes away its "do not
/// float". `again`: it only says so again, and tries its window a little later.
fn trap(again: bool) -> String {
    let open = "window.fbTried = (window.fbTried || 0) + 1; \
        window.fbActive = navigator.userActivation.isActive; window.fbOpened = !!window.open('/page-b')";
    let does = if again {
        format!("this.setAttribute(name, ''); setTimeout(() => {{ {open} }}, 120)")
    } else {
        open.to_string()
    };
    format!(
        "customElements.define('x-v', class extends HTMLVideoElement {{ \
         static observedAttributes = ['disablepictureinpicture']; \
         attributeChangedCallback(name, old, now) {{ if (now === null) {{ {does} }} }} }}, {{extends: 'video'}}); \
         {{ const w = document.createElement('video', {{is: 'x-v'}}); w.muted = true; w.srcObject = v.srcObject; \
         w.setAttribute('disablepictureinpicture', ''); v.replaceWith(w); w.play(); }} 1"
    )
}

pub fn float_click(ctx: &Ctx) -> Result<(), String> {
    for again in [false, true] {
        let url = format!("{}/video", ctx.base);
        let mut run = Run::start_with(ctx, &url, &["--e2e-focus".into()], |_| Ok(()))?;
        run.wait_for("the page", Duration::from_secs(45), |s| {
            front_title(s, "fb-e2e video")
        })?;
        run.script(false, &trap(again))?;
        let ready = "document.querySelector('video').readyState";
        run.script_until(false, "a picture", ready, WAIT, |v| v.as_i64() >= Some(1))?;
        run.key("alt+v")?;
        run.script_until(false, "the page's try", "window.fbTried || 0", WAIT, |v| {
            v.as_i64() >= Some(1)
        })?;
        let v = run.script(false, "[window.fbActive, window.fbOpened]")?;
        println!("  the page's try (again: {again}): active and opened {v}");
        std::thread::sleep(Duration::from_secs(1));
        let s = run.cmd(json!({"do": "noop"}))?;
        check(
            v == json!([true, false]) && tabs(&s).len() == 1,
            &format!("the lent click opens no window ({v})"),
            &s,
        )?;
        // It lasts a few seconds: then a click there is the person's again.
        std::thread::sleep(Duration::from_secs(5));
        clicked(&mut run, "void window.open('/page-b')")?;
        run.wait_for("a tab after a click", WAIT, |s| tabs(s).len() == 2)?;
        run.quit()?;
    }
    Ok(())
}
