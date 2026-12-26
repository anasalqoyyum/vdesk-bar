use crate::provider::Views;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::{connect_async, tungstenite::Message};
use vdesk_core::{model::WorkspaceId, BackendMode, DesktopInfo, DesktopSnapshot};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const SUBSCRIBE: &str = "sub -e workspace_updated";
const QUERY: &str = "query monitors";
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
struct Monitor {
    handle: isize,
    children: Vec<Workspace>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Workspace {
    name: String,
    display_name: String,
    is_displayed: bool,
    has_focus: bool,
    windows: usize,
}

fn unavailable(build: &str, error: String) -> Views {
    Views {
        cli: DesktopSnapshot {
            backend_mode: BackendMode::Astur,
            last_error: Some(error),
            ..DesktopSnapshot::empty(build)
        },
        monitors: HashMap::new(),
    }
}

fn map_views(monitors: Vec<Monitor>, build: &str) -> Result<Views, String> {
    let empty = DesktopSnapshot {
        backend_mode: BackendMode::Astur,
        can_switch: true,
        ..DesktopSnapshot::empty(build)
    };
    let mut cli = empty.clone();
    let mut views = HashMap::new();
    let mut focused = None;
    for monitor in monitors {
        let mut view = empty.clone();
        for (offset, w) in monitor.children.into_iter().enumerate() {
            if w.has_focus {
                focused = Some(monitor.handle);
            }
            let global = w.name.parse::<usize>().ok();
            if global.is_none() && w.name != format!("m{}-w{}", monitor.handle, offset + 1) {
                return Err("invalid Astur workspace identifier".into());
            }
            let desktop = DesktopInfo {
                id: WorkspaceId::Astur { name: w.name },
                index: global.unwrap_or(offset + 1),
                name: Some(w.display_name),
                is_active: w.is_displayed,
                is_occupied: w.windows > 0,
            };
            if global.is_some() {
                cli.desktops.push(DesktopInfo {
                    is_active: w.has_focus,
                    ..desktop.clone()
                });
            }
            view.desktops.push(desktop);
        }
        views.insert(monitor.handle, view);
    }
    // Shared numbers interleave monitors. Local numbers belong to the focused monitor.
    if cli.desktops.is_empty() {
        cli = focused
            .and_then(|h| views.get(&h))
            .cloned()
            .ok_or("no focused Astur workspace")?;
    } else {
        cli.desktops.sort_by_key(|d| d.index);
    }
    Ok(Views {
        cli,
        monitors: views,
    })
}

pub struct AsturWorker {
    commands: mpsc::UnboundedSender<String>,
    views: watch::Receiver<Views>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl AsturWorker {
    pub fn start(hwnd: HWND, msg: u32, endpoint: String, build: String) -> Result<Self, String> {
        let handle = hwnd.0 as isize;
        let (commands, mut rx) = mpsc::unbounded_channel();
        let (tx, views) = watch::channel(unavailable(&build, format!("connecting to {endpoint}")));
        let (stop, stopped) = oneshot::channel();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let thread = thread::Builder::new()
            .name("vdesk-astur".into())
            .spawn(move || {
                let publish = |next: Views| {
                    if *tx.borrow() != next {
                        tx.send_replace(next);
                        unsafe {
                            let _ = PostMessageW(HWND(handle as *mut _), msg, WPARAM(0), LPARAM(0));
                        }
                    }
                };
                runtime.block_on(async {
                    let run = async {
                        loop {
                            let Err(error) = session(&endpoint, &build, &mut rx, &publish).await
                            else {
                                break;
                            };
                            publish(unavailable(&build, format!("{endpoint}: {error}")));
                            sleep(Duration::from_secs(2)).await;
                            while rx.try_recv().is_ok() {}
                        }
                    };
                    tokio::select! { _ = stopped => (), _ = run => () }
                });
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            commands,
            views,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    pub fn views(&self) -> Views {
        self.views.borrow().clone()
    }

    pub fn focus(&self, name: &str) {
        let _ = self
            .commands
            .send(format!("command focus --workspace {name}"));
    }

    pub fn query(&self) {
        let _ = self.commands.send(QUERY.into());
    }
}

impl Drop for AsturWorker {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn session(
    endpoint: &str,
    build: &str,
    commands: &mut mpsc::UnboundedReceiver<String>,
    publish: &impl Fn(Views),
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut socket, _) = timeout(TIMEOUT, connect_async(endpoint)).await??;
    timeout(TIMEOUT, socket.send(Message::text(SUBSCRIBE))).await??;
    let mut subscribed = false;
    let mut pending = 0usize;
    loop {
        let outgoing = tokio::select! {
            _ = sleep(TIMEOUT), if !subscribed || pending > 0 => return Err("Astur response timed out".into()),
            cmd = commands.recv(), if subscribed && pending == 0 => {
                let Some(cmd) = cmd else { return Ok(()) };
                cmd
            }
            frame = socket.next() => {
                let message = frame.ok_or("Astur disconnected")??;
                let Message::Text(text) = message else { continue };
                let mut reply: Value = serde_json::from_str(&text)?;
                if reply["success"] != true {
                    return Err(reply["error"].as_str().unwrap_or("invalid Astur response").into());
                }
                match reply["messageType"].as_str() {
                    Some("client_response") if reply["clientMessage"] == SUBSCRIBE => {
                        subscribed = true;
                        QUERY.to_owned()
                    }
                    Some("event_subscription") if subscribed && reply["data"]["eventType"] == "workspace_updated" => QUERY.to_owned(),
                    Some("client_response") if reply["clientMessage"] == QUERY && pending > 0 => {
                        let monitors = serde_json::from_value(reply["data"]["monitors"].take())?;
                        publish(map_views(monitors,build)?);
                        pending -= 1;
                        continue;
                    }
                    _ => continue,
                }
            }
        };
        if outgoing == QUERY {
            pending += 1;
        }
        timeout(TIMEOUT, socket.send(Message::text(outgoing))).await??;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Provider;
    use serde_json::json;
    use std::net::{TcpListener, TcpStream};
    use tokio_tungstenite::tungstenite::{accept, WebSocket};
    use vdesk_core::{compute_layout, Config, LayoutOptions};

    fn monitor(handle: isize, names: [&str; 3], active: usize, focused: bool) -> Value {
        let children: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                json!({
                    "name": name, "displayName": format!("Label {i}"), "windows": usize::from(i==1),
                    "hasFocus": focused && i==active, "isDisplayed": i==active
                })
            })
            .collect();
        json!({"handle":handle,"children":children})
    }

    #[test]
    fn interleaved_shared_numbers_keep_independent_displayed_workspaces() {
        let data = json!([
            monitor(80, ["2", "4", "6"], 0, false),
            monitor(40, ["1", "3", "5"], 1, true)
        ]);
        let views = map_views(serde_json::from_value(data).unwrap(), "test").unwrap();
        assert_eq!(views.cli.active_desktop().unwrap().index, 3);
        assert_eq!(views.cli.desktops[1].index, 2);
        assert!(views.monitor(0).is_none());
        for (handle, dpi, active, next) in [(40, 96, 3, 5), (80, 144, 2, 4)] {
            let view = views.monitor(handle).unwrap();
            assert_eq!(view.active_desktop().unwrap().index, active);
            assert_eq!(view.adjacent_desktop_index(1), Some(next));
            let layout = compute_layout(view, &Config::default(), &LayoutOptions::new(48.0));
            let item = &layout.items[1];
            let scale = dpi as f32 / 96.0;
            assert_eq!(
                layout.hit_test_px(item.visual_rect.center_x() * scale, 24.0 * scale, dpi),
                Some(view.desktops[1].index)
            );
        }
        let view = views.monitor(80).unwrap();
        assert_eq!(view.visible_desktops(false).len(), 2);
        let layout = compute_layout(view, &Config::default(), &LayoutOptions::new(48.0));
        assert_eq!(
            layout.items.iter().map(|d| d.opacity).collect::<Vec<_>>(),
            [1.0, 0.82, 0.34]
        );
    }

    fn respond(ws: &mut WebSocket<TcpStream>, command: &str, data: Value) {
        assert_eq!(ws.read().unwrap().into_text().unwrap().as_str(), command);
        ws.send(Message::text(json!({"success":true,"messageType":"client_response","clientMessage":command,"data":data}).to_string())).unwrap();
    }

    fn state(active: usize) -> Value {
        json!({"monitors":[monitor(11,["m11-w1","m11-w2","m11-w3"],0,false),
            monitor(22,["m22-w1","m22-w2","m22-w3"],active,true)]})
    }

    fn wait_for(provider: &Provider, check: impl Fn(&Views) -> bool) -> Views {
        let start = std::time::Instant::now();
        loop {
            let views = provider.views();
            if check(&views) {
                return views;
            }
            assert!(start.elapsed() < TIMEOUT, "{}", views.cli.status_summary());
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn falls_back_to_native_until_astur_reconnects_and_waits_for_events_to_change_focus() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("ws://{}", listener.local_addr().unwrap());
        let mut provider = Provider::Astur {
            worker: AsturWorker::start(HWND::default(), 0, endpoint, "test".into()).unwrap(),
            native: None,
        };
        let sync = |provider: &mut Provider| {
            provider.sync_native_fallback(HWND::default(), 0, true, &Config::default())
        };
        let connect = || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(TIMEOUT)).unwrap();
            let mut ws = accept(stream).unwrap();
            respond(
                &mut ws,
                SUBSCRIBE,
                json!({"subscriptionId":"astur-workspaces"}),
            );
            respond(&mut ws, QUERY, state(0));
            ws
        };
        let mut ws = connect();
        let views = wait_for(&provider, |v| v.cli.can_switch);
        sync(&mut provider);
        assert_eq!(provider.views().cli.backend_mode, BackendMode::Astur);
        provider.switch(&views.cli.desktops[1]);
        respond(&mut ws, "command focus --workspace m22-w2", json!({}));
        provider.step(views.monitor(11).unwrap(), 1);
        respond(&mut ws, "command focus --workspace m11-w2", json!({}));
        assert_eq!(provider.views().cli.active_desktop().unwrap().index, 1);
        ws.send(Message::text(json!({"success":true,"messageType":"event_subscription","data":{"eventType":"workspace_updated"}}).to_string())).unwrap();
        respond(&mut ws, QUERY, state(1));
        wait_for(&provider, |v| {
            v.cli.active_desktop().is_some_and(|d| d.index == 2)
        });
        drop(ws);
        let offline = wait_for(&provider, |v| !v.cli.can_switch);
        assert_eq!(offline.cli.backend_mode, BackendMode::Astur);
        assert!(offline.monitors.is_empty());
        sync(&mut provider);
        let native = provider.views();
        assert_ne!(native.cli.backend_mode, BackendMode::Astur);
        assert!(native.monitor(11).is_some());
        assert!(provider.astur_error().is_some());
        let _reconnected = connect();
        let start = std::time::Instant::now();
        while provider.astur_error().is_some() {
            assert!(start.elapsed() < TIMEOUT);
            thread::sleep(Duration::from_millis(10));
        }
        sync(&mut provider);
        let restored = provider.views();
        assert_eq!(restored.cli.backend_mode, BackendMode::Astur);
        assert!(restored.cli.can_switch);
    }
}
