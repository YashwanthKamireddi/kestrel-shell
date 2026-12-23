//! rig-pointer move X Y | click X Y [right|middle] | drag X1 Y1 X2 Y2 | hold X1 Y1 X2 Y2 MS | sweep X1 Y1 X2 Y2 N MS | glide X1 Y1 X2 Y2 MS | scroll X Y LINES
//! Drives a virtual pointer on the compositor in WAYLAND_DISPLAY (the test rig).

use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, QueueHandle, globals::GlobalListContents};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};
use wayland_client::protocol::wl_pointer::{Axis, ButtonState};

struct S;
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for S {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wl_seat::WlSeat, ()> for S {
    fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<ZwlrVirtualPointerManagerV1, ()> for S {
    fn event(_: &mut Self, _: &ZwlrVirtualPointerManagerV1, _: <ZwlrVirtualPointerManagerV1 as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<ZwlrVirtualPointerV1, ()> for S {
    fn event(_: &mut Self, _: &ZwlrVirtualPointerV1, _: <ZwlrVirtualPointerV1 as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let num = |i: usize| a.get(i).and_then(|v| v.parse::<u32>().ok()).expect("number");
    let conn = Connection::connect_to_env().expect("wayland");
    let (globals, mut q) = wayland_client::globals::registry_queue_init::<S>(&conn).expect("registry");
    let qh = q.handle();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ()).expect("seat");
    let mgr: ZwlrVirtualPointerManagerV1 = globals.bind(&qh, 1..=2, ()).expect("virtual pointer");
    let p = mgr.create_virtual_pointer(Some(&seat), &qh, ());
    let (w, h) = (1920, 1080);
    let t = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u32;
    let mv = |x: u32, y: u32| {
        p.motion_absolute(t(), x, y, w, h);
        p.frame();
    };
    match a[0].as_str() {
        "move" => mv(num(1), num(2)),
        "click" => {
            mv(num(1), num(2));
            let btn = match a.get(3).map(String::as_str) { Some("right") => 0x111, Some("middle") => 0x112, _ => 0x110 };
            conn.flush().ok();
            std::thread::sleep(std::time::Duration::from_millis(60));
            p.button(t(), btn, ButtonState::Pressed);
            p.frame();
            conn.flush().ok();
            std::thread::sleep(std::time::Duration::from_millis(60));
            p.button(t(), btn, ButtonState::Released);
            p.frame();
        }
        "drag" | "hold" => {
            // Press at X1 Y1, move to X2 Y2 in steps, release ("hold": wait MS first, still
            // pressed, for a screenshot in the middle of a drag).
            let (x1, y1, x2, y2) = (num(1) as f64, num(2) as f64, num(3) as f64, num(4) as f64);
            mv(x1 as u32, y1 as u32);
            conn.flush().ok();
            std::thread::sleep(std::time::Duration::from_millis(60));
            p.button(t(), 0x110, ButtonState::Pressed);
            p.frame();
            for i in 1..=12 {
                let k = f64::from(i) / 12.0;
                conn.flush().ok();
                std::thread::sleep(std::time::Duration::from_millis(30));
                mv((x1 + (x2 - x1) * k) as u32, (y1 + (y2 - y1) * k) as u32);
            }
            conn.flush().ok();
            std::thread::sleep(std::time::Duration::from_millis(if a[0] == "hold" {
                u64::from(num(5))
            } else {
                60
            }));
            p.button(t(), 0x110, ButtonState::Released);
            p.frame();
        }
        "sweep" => {
            // Move from X1 Y1 to X2 Y2 in N steps, MS apart (a real mouse's stream of motion).
            let (x1, y1, x2, y2) = (num(1) as f64, num(2) as f64, num(3) as f64, num(4) as f64);
            let (n, ms) = (num(5).max(1), u64::from(num(6)));
            for i in 0..=n {
                let k = f64::from(i) / f64::from(n);
                mv((x1 + (x2 - x1) * k) as u32, (y1 + (y2 - y1) * k) as u32);
                conn.flush().ok();
                std::thread::sleep(std::time::Duration::from_millis(ms));
            }
        }
        "glide" => {
            // A hand's movement from X1 Y1 to X2 Y2 over MS: eased in and out (smoothstep's
            // cubic: slow start, quick middle, settling end) along a slight arc (a quadratic
            // Bézier whose control point sits off the straight line by 8 % of its length), at
            // 120 updates a second (for showcase recordings).
            let (x1, y1, x2, y2) = (num(1) as f64, num(2) as f64, num(3) as f64, num(4) as f64);
            let ms = f64::from(num(5).max(1));
            let (dx, dy) = (x2 - x1, y2 - y1);
            let (cx, cy) = ((x1 + x2) / 2.0 - dy * 0.08, (y1 + y2) / 2.0 + dx * 0.08);
            let steps = ((ms / 1000.0) * 120.0).ceil().max(1.0) as u32;
            let start = std::time::Instant::now();
            for i in 0..=steps {
                let k = f64::from(i) / f64::from(steps);
                let e = k * k * (3.0 - 2.0 * k);
                let u = 1.0 - e;
                let x = u * u * x1 + 2.0 * u * e * cx + e * e * x2;
                let y = u * u * y1 + 2.0 * u * e * cy + e * e * y2;
                mv(x.round().clamp(0.0, 1919.0) as u32, y.round().clamp(0.0, 1079.0) as u32);
                conn.flush().ok();
                let due = std::time::Duration::from_secs_f64(ms / 1000.0 * k);
                if let Some(wait) = due.checked_sub(start.elapsed()) {
                    std::thread::sleep(wait);
                }
            }
        }
        "scroll" => {
            mv(num(1), num(2));
            let lines: f64 = a[3].parse().unwrap();
            // As a mouse wheel: its notches (discrete steps), not touchpad pixels.
            p.axis_source(wayland_client::protocol::wl_pointer::AxisSource::Wheel);
            p.axis_discrete(t(), Axis::VerticalScroll, lines * 15.0, lines as i32);
            p.frame();
        }
        "fingers" => {
            // A touchpad's two-finger scroll: N steps of PX pixels each (negative: up), as
            // fingers send them (source Finger, plain axis values), then the fingers lift.
            mv(num(1), num(2));
            let px: f64 = a[3].parse().unwrap();
            let n: u32 = a[4].parse().unwrap();
            for _ in 0..n {
                p.axis_source(wayland_client::protocol::wl_pointer::AxisSource::Finger);
                p.axis(t(), Axis::VerticalScroll, px);
                p.frame();
                q.roundtrip(&mut S).ok();
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            p.axis_source(wayland_client::protocol::wl_pointer::AxisSource::Finger);
            p.axis_stop(t(), Axis::VerticalScroll);
            p.frame();
        }
        _ => eprintln!("rig-pointer move X Y | click X Y [right|middle] | drag X1 Y1 X2 Y2 | hold X1 Y1 X2 Y2 MS | sweep X1 Y1 X2 Y2 N MS | glide X1 Y1 X2 Y2 MS | scroll X Y LINES | fingers X Y PX N"),
    }
    q.roundtrip(&mut S).ok();
    std::thread::sleep(std::time::Duration::from_millis(50));
    p.destroy();
    q.roundtrip(&mut S).ok();
}
