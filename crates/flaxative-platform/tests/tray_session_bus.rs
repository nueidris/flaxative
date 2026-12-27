//! Desktop shell 2 (spike): the Linux tray over StatusNotifierItem, on a private bus.
//!
//! The harness Task 21 reuses: a private `dbus-daemon` (a minimal configuration that activates
//! no service, so nothing reaches the desktop), a fake `org.kde.StatusNotifierWatcher` and a
//! fake host. The item is `ksni`'s (Desktop shell spec §5.5, Q11: the spike chose it). It finds
//! the session bus through `DBUS_SESSION_BUS_ADDRESS`, read once per connection, so the item
//! runs in a child process (this test binary again, running only [`tray_side`]) with that
//! variable pointing at the private bus. The child reports what the item saw as lines starting
//! with `TRAY ` on its standard output, and stops when its standard input closes.
//!
//! The fake watcher answers what an item and a host call (`RegisterStatusNotifierItem`,
//! `RegisterStatusNotifierHost`, the properties `RegisteredStatusNotifierItems`,
//! `IsStatusNotifierHostRegistered`, `ProtocolVersion`) and emits the watcher's signals. The
//! fake host reads the item's properties, its `com.canonical.dbusmenu` layout, and sends
//! `ProvideXdgActivationToken`, `Activate` and a menu `Event` as a panel does. It drops an item
//! whose name loses its owner (`StatusNotifierItemUnregistered`), as Plasma's watcher does.
//!
//! Desktop shell 21 runs the client's own tray (`flaxative_platform::tray::linux::SniTray`) the
//! same way: the child ([`linux_tray_side`]) reads `set <model>` and `remove` from its standard
//! input and reports `set ok`, `remove ok` and every `TrayEvent` (`event …`).
//!
//! Needs `dbus-daemon` (Debian/Ubuntu package `dbus`).
#![cfg(all(unix, not(target_os = "macos")))]

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use zbus::message::Type;
use zbus::{Connection, OwnedVariant, Variant};

/// Set in the child process: run the item side ([`tray_side`]).
const CHILD: &str = "FLUXER_TRAY_BUS_CHILD";
/// `strict` (the default: `spawn` fails without a watcher or a host) or `assume` (the item
/// waits for a watcher, as Task 21 runs it).
const MODE: &str = "FLUXER_TRAY_BUS_MODE";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
/// Where `ksni` serves the item and its menu.
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const MENU_IFACE: &str = "com.canonical.dbusmenu";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// How long any one step may take.
const WAIT: Duration = Duration::from_secs(10);

/// A private bus: the daemon is killed when this is dropped.
struct Bus {
    daemon: Child,
    address: String,
    _dir: tempfile::TempDir,
}

impl Bus {
    fn start() -> Self {
        assert!(
            which_dbus_daemon().is_some(),
            "dbus-daemon is needed (Debian/Ubuntu package `dbus`)"
        );
        let dir = tempfile::tempdir().expect("temp dir");
        // No <servicedir>: nothing is activated, the desktop's own watcher included.
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
            dir.path().display()
        );
        let config_path = dir.path().join("bus.conf");
        std::fs::write(&config_path, config).expect("write bus config");
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config_path.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("dbus-daemon runs (Debian/Ubuntu package `dbus`)");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("stdout"))
            .read_line(&mut address)
            .expect("the bus address");
        let address = address.trim().to_owned();
        assert!(!address.is_empty(), "dbus-daemon printed no address");
        Self {
            daemon,
            address,
            _dir: dir,
        }
    }

    fn connect(&self) -> Connection {
        zbus::block_on(zbus::connection::Builder::address(self.address.as_str()).build())
            .expect("connect to the private bus")
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

fn which_dbus_daemon() -> Option<std::path::PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join("dbus-daemon"))
            .find(|path| path.exists())
    })
}

/// A fake `org.kde.StatusNotifierWatcher`. Each registered item's service name goes to
/// `registered`. [`FakeWatcher::stop`] gives the name up, as a panel that quits.
struct FakeWatcher {
    connection: Connection,
    items: Arc<Mutex<Vec<String>>>,
    registered: mpsc::Receiver<String>,
}

impl FakeWatcher {
    /// Serves the watcher on `bus`; `host` says whether a host counts as registered from the
    /// start. Returns once the name is owned.
    fn start(bus: &Bus, host: bool) -> Self {
        let connection = bus.connect();
        let items = Arc::new(Mutex::new(Vec::new()));
        let host = Arc::new(AtomicBool::new(host));
        let (registered_tx, registered) = mpsc::channel();
        let mut calls = zbus::MessageStream::from(&connection);
        // An item whose name loses its owner is dropped, as Plasma's watcher does.
        let rule = zbus::MatchRule::try_from(
            "type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged'",
        )
        .expect("a match rule");
        zbus::block_on(async {
            zbus::fdo::DBusProxy::new(&connection)
                .await?
                .add_match_rule(rule)
                .await
        })
        .expect("watch name owners");
        {
            let connection = connection.clone();
            let items = Arc::clone(&items);
            std::thread::spawn(move || {
                zbus::block_on(async move {
                    while let Some(Ok(call)) = calls.next().await {
                        let header = call.header();
                        if header.message_type() == Type::Signal
                            && header.member().map(|m| m.as_str()) == Some("NameOwnerChanged")
                        {
                            let Ok((name, _old, new)) =
                                call.body().deserialize::<(String, String, String)>()
                            else {
                                continue;
                            };
                            let gone = new.is_empty() && {
                                let mut items = items.lock().expect("items");
                                let before = items.len();
                                items.retain(|item| *item != name);
                                items.len() != before
                            };
                            if gone {
                                let _ = connection
                                    .emit_signal(
                                        None::<&str>,
                                        WATCHER_PATH,
                                        WATCHER,
                                        "StatusNotifierItemUnregistered",
                                        &name,
                                    )
                                    .await;
                            }
                            continue;
                        }
                        if header.message_type() != Type::MethodCall
                            || header.path().map(|p| p.as_str()) != Some(WATCHER_PATH)
                        {
                            continue;
                        }
                        let interface = header.interface().map(|i| i.as_str().to_owned());
                        let member = header.member().map(|m| m.as_str().to_owned());
                        let replied = match (interface.as_deref(), member.as_deref()) {
                            (Some(WATCHER), Some("RegisterStatusNotifierItem")) => {
                                let service: String =
                                    call.body().deserialize().expect("a service name");
                                // An object path alone means "on the caller's connection".
                                let service = if service.starts_with('/') {
                                    header.sender().map(|s| s.to_string()).unwrap_or_default()
                                } else {
                                    service
                                };
                                items.lock().expect("items").push(service.clone());
                                let replied = connection.reply(&header, &()).await;
                                let _ = connection
                                    .emit_signal(
                                        None::<&str>,
                                        WATCHER_PATH,
                                        WATCHER,
                                        "StatusNotifierItemRegistered",
                                        &service,
                                    )
                                    .await;
                                let _ = registered_tx.send(service);
                                replied
                            }
                            (Some(WATCHER), Some("RegisterStatusNotifierHost")) => {
                                host.store(true, Ordering::Release);
                                let replied = connection.reply(&header, &()).await;
                                let _ = connection
                                    .emit_signal(
                                        None::<&str>,
                                        WATCHER_PATH,
                                        WATCHER,
                                        "StatusNotifierHostRegistered",
                                        &(),
                                    )
                                    .await;
                                replied
                            }
                            (Some(PROPERTIES), Some("Get")) => {
                                let (_, name): (String, String) =
                                    call.body().deserialize().expect("Get(ss)");
                                let items = items.lock().expect("items").clone();
                                let value = match name.as_str() {
                                    "IsStatusNotifierHostRegistered" => {
                                        Some(Variant::from(host.load(Ordering::Acquire)))
                                    }
                                    "RegisteredStatusNotifierItems" => Some(Variant::from(items)),
                                    "ProtocolVersion" => Some(Variant::from(0i32)),
                                    _ => None,
                                };
                                match value {
                                    Some(value) => connection.reply(&header, &value).await,
                                    None => {
                                        connection
                                            .reply_error(
                                                &header,
                                                "org.freedesktop.DBus.Error.UnknownProperty",
                                                &name,
                                            )
                                            .await
                                    }
                                }
                            }
                            (Some(PROPERTIES), Some("GetAll")) => {
                                let items = items.lock().expect("items").clone();
                                let mut all: HashMap<&str, Variant<'_>> = HashMap::new();
                                all.insert(
                                    "IsStatusNotifierHostRegistered",
                                    Variant::from(host.load(Ordering::Acquire)),
                                );
                                all.insert("RegisteredStatusNotifierItems", Variant::from(items));
                                all.insert("ProtocolVersion", Variant::from(0i32));
                                connection.reply(&header, &all).await
                            }
                            _ => {
                                connection
                                    .reply_error(
                                        &header,
                                        "org.freedesktop.DBus.Error.UnknownMethod",
                                        &"not served by the fake watcher",
                                    )
                                    .await
                            }
                        };
                        // The caller may be gone (a child that ended): not the watcher's fault.
                        let _ = replied;
                    }
                });
            });
        }
        zbus::block_on(connection.request_name(WATCHER)).expect("own the watcher name");
        Self {
            connection,
            items,
            registered,
        }
    }

    /// The next item that registers, within [`WAIT`].
    fn next_registration(&self) -> String {
        self.registered
            .recv_timeout(WAIT)
            .expect("an item registered with the watcher")
    }

    /// The items registered now.
    fn items(&self) -> Vec<String> {
        self.items.lock().expect("items").clone()
    }

    /// Gives the watcher name up, as a panel that quits or restarts.
    fn stop(self) {
        zbus::block_on(self.connection.release_name(WATCHER)).expect("release the watcher name");
        drop(self.items);
    }
}

/// A fake StatusNotifierHost: what a panel calls on the watcher and on an item.
struct FakeHost {
    connection: Connection,
}

impl FakeHost {
    fn new(bus: &Bus) -> Self {
        Self {
            connection: bus.connect(),
        }
    }

    fn register(&self) {
        let name = self
            .connection
            .unique_name()
            .expect("a unique name")
            .to_string();
        zbus::block_on(self.connection.call_method(
            Some(WATCHER),
            WATCHER_PATH,
            Some(WATCHER),
            "RegisterStatusNotifierHost",
            &name,
        ))
        .expect("RegisterStatusNotifierHost");
    }

    fn watcher_property(&self, name: &str) -> OwnedVariant {
        let reply = zbus::block_on(self.connection.call_method(
            Some(WATCHER),
            WATCHER_PATH,
            Some(PROPERTIES),
            "Get",
            &(WATCHER, name),
        ))
        .expect("the watcher's property");
        reply.body().deserialize().expect("a variant")
    }

    fn item_properties(&self, item: &str) -> HashMap<String, OwnedVariant> {
        let reply = zbus::block_on(self.connection.call_method(
            Some(item),
            ITEM_PATH,
            Some(PROPERTIES),
            "GetAll",
            &ITEM_IFACE,
        ))
        .expect("the item's properties");
        reply.body().deserialize().expect("a{sv}")
    }

    fn layout(&self, item: &str) -> MenuNode {
        let reply = zbus::block_on(self.connection.call_method(
            Some(item),
            MENU_PATH,
            Some(MENU_IFACE),
            "GetLayout",
            &(0i32, -1i32, Vec::<String>::new()),
        ))
        .expect("the menu layout");
        let body = reply.body();
        let reply: zbus::Structure<'_> = body.deserialize().expect("(u(ia{sv}av))");
        let [Variant::U32(_revision), Variant::Structure(layout)] = reply.fields() else {
            panic!("GetLayout replies (u(ia{{sv}}av)): {reply:?}");
        };
        MenuNode::from_fields(layout.fields())
    }

    fn provide_token(&self, item: &str, token: &str) {
        zbus::block_on(self.connection.call_method(
            Some(item),
            ITEM_PATH,
            Some(ITEM_IFACE),
            "ProvideXdgActivationToken",
            &token,
        ))
        .expect("ProvideXdgActivationToken");
    }

    fn activate(&self, item: &str) {
        zbus::block_on(self.connection.call_method(
            Some(item),
            ITEM_PATH,
            Some(ITEM_IFACE),
            "Activate",
            &(10i32, 20i32),
        ))
        .expect("Activate");
    }

    fn click(&self, item: &str, id: i32) {
        zbus::block_on(self.connection.call_method(
            Some(item),
            MENU_PATH,
            Some(MENU_IFACE),
            "Event",
            &(id, "clicked", Variant::from(0i32), 0u32),
        ))
        .expect("Event clicked");
    }
}

/// One row of a dbusmenu layout, with the properties the tray uses.
#[derive(Debug, Clone, PartialEq, Default)]
struct MenuNode {
    id: i32,
    label: Option<String>,
    kind: Option<String>,
    toggle_type: Option<String>,
    toggle_state: Option<i32>,
    children_display: Option<String>,
    /// `None`: the default, enabled.
    enabled: Option<bool>,
    children: Vec<MenuNode>,
}

impl MenuNode {
    /// From the fields of `(ia{sv}av)`.
    fn from_fields(fields: &[Variant<'_>]) -> Self {
        let mut node = MenuNode::default();
        if let Some(Variant::I32(id)) = fields.first() {
            node.id = *id;
        }
        if let Some(Variant::Dict(properties)) = fields.get(1) {
            for (key, value) in properties.iter() {
                let Variant::Str(key) = key else { continue };
                let value = unwrap_variant(value);
                match (key.as_str(), value) {
                    ("label", Variant::Str(s)) => node.label = Some(s.to_string()),
                    ("type", Variant::Str(s)) => node.kind = Some(s.to_string()),
                    ("toggle-type", Variant::Str(s)) => node.toggle_type = Some(s.to_string()),
                    ("toggle-state", Variant::I32(i)) => node.toggle_state = Some(*i),
                    ("enabled", Variant::Bool(b)) => node.enabled = Some(*b),
                    ("children-display", Variant::Str(s)) => {
                        node.children_display = Some(s.to_string());
                    }
                    _ => {}
                }
            }
        }
        if let Some(Variant::Array(children)) = fields.get(2) {
            for child in children.inner() {
                if let Variant::Structure(child) = unwrap_variant(child) {
                    node.children.push(MenuNode::from_fields(child.fields()));
                }
            }
        }
        node
    }

    /// The labels of the children, separators as `---`.
    fn labels(&self) -> Vec<String> {
        self.children
            .iter()
            .map(|child| {
                if child.kind.as_deref() == Some("separator") {
                    "---".to_owned()
                } else {
                    child.label.clone().unwrap_or_default()
                }
            })
            .collect()
    }

    fn child(&self, label: &str) -> &MenuNode {
        self.children
            .iter()
            .find(|child| child.label.as_deref() == Some(label))
            .unwrap_or_else(|| panic!("no row {label:?} in {:?}", self.labels()))
    }
}

fn unwrap_variant<'a, 'b>(value: &'a Variant<'b>) -> &'a Variant<'b> {
    match value {
        Variant::Variant(inner) => unwrap_variant(inner),
        other => other,
    }
}

fn string(value: &OwnedVariant) -> String {
    match unwrap_variant(value) {
        Variant::Str(s) => s.to_string(),
        Variant::ObjectPath(p) => p.to_string(),
        other => panic!("not a string: {other:?}"),
    }
}

/// The sizes of an `a(iiay)` pixmap list, and whether every pixmap's data is width × height × 4.
fn pixmap_sizes(value: &OwnedVariant) -> Vec<(i32, i32)> {
    let Variant::Array(pixmaps) = unwrap_variant(value) else {
        panic!("not an array: {value:?}");
    };
    pixmaps
        .inner()
        .iter()
        .map(|pixmap| {
            let Variant::Structure(pixmap) = pixmap else {
                panic!("not a pixmap: {pixmap:?}");
            };
            let [Variant::I32(w), Variant::I32(h), Variant::Array(data)] = pixmap.fields() else {
                panic!("not (iiay): {pixmap:?}");
            };
            assert_eq!(data.len(), (*w * *h * 4) as usize, "ARGB32 data of {w}×{h}");
            (*w, *h)
        })
        .collect()
}

/// The item side, run in a child process on the private bus.
struct TrayProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: mpsc::Receiver<String>,
    seen: Vec<String>,
    /// Reports not awaited yet.
    pending: Vec<String>,
}

impl TrayProcess {
    fn start(bus: &Bus, mode: &str) -> Self {
        Self::spawn(bus, "tray_side", mode)
    }

    /// The client's own Linux tray (`SniTray`, Desktop shell 21) in the child, driven by
    /// [`TrayProcess::send`].
    fn linux(bus: &Bus) -> Self {
        Self::spawn(bus, "linux_tray_side", "linux")
    }

    fn spawn(bus: &Bus, side: &str, mode: &str) -> Self {
        let mut child = Command::new(std::env::current_exe().expect("this test binary"))
            .args([side, "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .env(MODE, mode)
            .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start the item side");
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("stdout");
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                // The test harness may print `test tray_side ... ` before the first report.
                if let Some(at) = line.find("TRAY ") {
                    let _ = tx.send(line[at + "TRAY ".len()..].to_owned());
                }
            }
        });
        Self {
            child,
            stdin,
            lines,
            seen: Vec::new(),
            pending: Vec::new(),
        }
    }

    /// Sends one command line to the child.
    fn send(&mut self, command: &str) {
        use std::io::Write;
        let stdin = self.stdin.as_mut().expect("the child's stdin");
        writeln!(stdin, "{command}").expect("write a command");
        stdin.flush().expect("flush the command");
    }

    /// Waits for the report `expected`, or takes it from the reports that came while another
    /// was awaited (the tray reports from more than one thread); every report is kept for the
    /// failure message.
    fn expect(&mut self, expected: &str) {
        if let Some(at) = self.pending.iter().position(|line| line == expected) {
            self.pending.remove(at);
            return;
        }
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) if line == expected => {
                    self.seen.push(line);
                    return;
                }
                Ok(line) => {
                    self.seen.push(line.clone());
                    self.pending.push(line);
                }
                Err(_) => panic!(
                    "the item side did not report {expected:?}; it reported {:?}",
                    self.seen
                ),
            }
        }
    }
}

impl Drop for TrayProcess {
    fn drop(&mut self) {
        // Closing stdin asks the item side to shut down; kill it if it does not.
        drop(self.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn tray_registers_and_exposes_menu() {
    let bus = Bus::start();
    let watcher = FakeWatcher::start(&bus, true);
    let host = FakeHost::new(&bus);
    host.register();
    let mut tray = TrayProcess::start(&bus, "strict");
    tray.expect("spawned");
    let item = watcher.next_registration();
    assert!(
        item.starts_with("org.kde.StatusNotifierItem-"),
        "registered as {item:?}"
    );

    let properties = host.item_properties(&item);
    assert_eq!(string(&properties["Id"]), "flaxative");
    assert_eq!(string(&properties["Category"]), "Communications");
    assert_eq!(string(&properties["Title"]), "Aurora");
    assert_eq!(string(&properties["Status"]), "Active");
    assert_eq!(string(&properties["Menu"]), MENU_PATH);
    // Pixmaps only: no icon theme lookup.
    assert_eq!(string(&properties["IconName"]), "");
    assert_eq!(
        pixmap_sizes(&properties["IconPixmap"]),
        [(16, 16), (22, 22), (32, 32)]
    );
    let Variant::Structure(tool_tip) = unwrap_variant(&properties["ToolTip"]) else {
        panic!("ToolTip is (sa(iiay)ss)");
    };
    assert!(
        matches!(tool_tip.fields().get(2), Some(Variant::Str(s)) if s.as_str() == "Flaxative"),
        "{tool_tip:?}"
    );

    let menu = host.layout(&item);
    assert_eq!(
        menu.labels(),
        ["Show Flaxative", "---", "Status", "---", "Quit Flaxative"]
    );
    let status = menu.child("Status");
    assert_eq!(status.children_display.as_deref(), Some("submenu"));
    assert_eq!(
        status.labels(),
        ["Online", "Idle", "Do Not Disturb", "Invisible"]
    );
    for row in &status.children {
        assert_eq!(row.toggle_type.as_deref(), Some("radio"), "{row:?}");
    }
    let states: Vec<_> = status.children.iter().map(|r| r.toggle_state).collect();
    assert_eq!(states, [Some(1), Some(0), Some(0), Some(0)]);
}

#[test]
fn activate_and_menu_click_come_back() {
    let bus = Bus::start();
    let watcher = FakeWatcher::start(&bus, true);
    let host = FakeHost::new(&bus);
    host.register();
    let mut tray = TrayProcess::start(&bus, "strict");
    tray.expect("spawned");
    let item = watcher.next_registration();

    // A click without a token (X11, or a host that does not send one).
    host.activate(&item);
    tray.expect("activate token=none");
    // KDE sends the token just before `Activate`: it reaches the click.
    host.provide_token(&item, "kwin-token-1");
    host.activate(&item);
    tray.expect("activate token=kwin-token-1");

    let menu = host.layout(&item);
    host.click(&item, menu.child("Show Flaxative").id);
    tray.expect("menu show");
    let idle = menu.child("Status").child("Idle").id;
    host.click(&item, idle);
    tray.expect("status Idle");
    // The radio group follows the model without the host having to ask twice.
    let menu = host.layout(&item);
    let states: Vec<_> = menu
        .child("Status")
        .children
        .iter()
        .map(|r| r.toggle_state)
        .collect();
    assert_eq!(states, [Some(0), Some(1), Some(0), Some(0)]);
    host.click(&item, menu.child("Quit Flaxative").id);
    tray.expect("menu quit");
}

#[test]
fn no_watcher_is_reported() {
    let bus = Bus::start();
    // Strict: `spawn` says there is no watcher.
    let mut strict = TrayProcess::start(&bus, "strict");
    strict.expect("spawn-error no-watcher");
    // Waiting (Task 21): the item runs and reports the watcher offline.
    let mut waiting = TrayProcess::start(&bus, "assume");
    waiting.expect("watcher offline no-watcher");
    waiting.expect("spawned");
}

#[test]
fn no_host_is_reported() {
    let bus = Bus::start();
    let watcher = FakeWatcher::start(&bus, false);
    let mut tray = TrayProcess::start(&bus, "strict");
    tray.expect("spawn-error no-host");
    // The item did register before it asked about a host; the client's own availability
    // probe (Task 21) reads the same property.
    let _ = watcher.next_registration();
    let host = FakeHost::new(&bus);
    let registered = host.watcher_property("IsStatusNotifierHostRegistered");
    assert!(matches!(unwrap_variant(&registered), Variant::Bool(false)));
}

#[test]
fn host_appearing_later_registers() {
    let bus = Bus::start();
    // No watcher at all yet (the panel has not started): the item waits.
    let mut tray = TrayProcess::start(&bus, "assume");
    tray.expect("watcher offline no-watcher");
    tray.expect("spawned");

    // The panel starts: a watcher without a host, then its host.
    let watcher = FakeWatcher::start(&bus, false);
    tray.expect("watcher online");
    let item = watcher.next_registration();
    let host = FakeHost::new(&bus);
    let signals = zbus::block_on(zbus::MessageStream::for_match_rule(
        "type='signal',interface='org.kde.StatusNotifierWatcher',member='StatusNotifierHostRegistered'",
        &host.connection,
        None,
    ))
    .expect("subscribe to StatusNotifierHostRegistered");
    let (signal_tx, signal_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut signals = signals;
        let next = zbus::block_on(signals.next());
        let _ = signal_tx.send(matches!(next, Some(Ok(_))));
    });
    host.register();
    assert_eq!(
        signal_rx.recv_timeout(WAIT),
        Ok(true),
        "StatusNotifierHostRegistered was emitted"
    );
    let registered = host.watcher_property("RegisteredStatusNotifierItems");
    let Variant::Array(items) = unwrap_variant(&registered) else {
        panic!("an array of names");
    };
    assert!(
        items
            .inner()
            .iter()
            .any(|name| matches!(name, Variant::Str(s) if s.as_str() == item)),
        "{items:?}"
    );
    assert_eq!(string(&host.item_properties(&item)["Id"]), "flaxative");

    // The panel restarts: the item notices and registers with the new watcher.
    watcher.stop();
    tray.expect("watcher offline gone");
    let watcher = FakeWatcher::start(&bus, true);
    tray.expect("watcher online");
    let again = watcher.next_registration();
    assert_eq!(again, item, "the same item registers again");
}

/// The item side, in the child process [`TrayProcess::start`] starts. Does nothing in a plain
/// test run.
#[test]
fn tray_side() {
    use ksni::blocking::TrayMethods;

    if std::env::var_os(CHILD).is_none() {
        return;
    }
    let assume = std::env::var(MODE).as_deref() == Ok("assume");
    let spawned = TestTray { status: 0 }.assume_sni_available(assume).spawn();
    let handle = match spawned {
        Ok(handle) => handle,
        Err(error) => {
            report(&format!("spawn-error {}", error_kind(&error)));
            return;
        }
    };
    report("spawned");
    // Runs until the parent closes stdin.
    let mut line = String::new();
    while std::io::stdin().read_line(&mut line).is_ok_and(|n| n > 0) {
        line.clear();
    }
    handle.shutdown().wait();
}

/// One report line to the parent.
fn report(line: &str) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "TRAY {line}");
    let _ = out.flush();
}

/// What a `ksni` error means for the tray's availability.
fn error_kind(error: &ksni::Error) -> &'static str {
    match error {
        // `ksni` does not re-export its zbus 5, so the variant is told by its name.
        ksni::Error::Watcher(error) if format!("{error:?}").starts_with("ServiceUnknown") => {
            "no-watcher"
        }
        ksni::Error::Watcher(_) => "watcher",
        ksni::Error::WontShow => "no-host",
        ksni::Error::Dbus(_) => "dbus",
        _ => "other",
    }
}

/// The client's menu in small: a row, a radio group in a submenu, separators, a last row.
struct TestTray {
    status: usize,
}

const STATUSES: [&str; 4] = ["Online", "Idle", "Do Not Disturb", "Invisible"];

/// A square ARGB32 pixmap (network byte order), opaque Flaxative blue.
fn pixmap(size: i32) -> ksni::Icon {
    let data = [0xff, 0x58, 0x65, 0xf2].repeat((size * size) as usize);
    ksni::Icon {
        width: size,
        height: size,
        data,
    }
}

impl ksni::Tray for TestTray {
    fn id(&self) -> String {
        "flaxative".to_owned()
    }

    fn title(&self) -> String {
        "Flaxative".to_owned()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::Communications
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [16, 22, 32].into_iter().map(pixmap).collect()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Flaxative".to_owned(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let token = ksni::current_xdg_activation_token();
        report(&format!(
            "activate token={}",
            token.as_deref().unwrap_or("none")
        ));
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{RadioGroup, RadioItem, StandardItem, SubMenu};
        vec![
            StandardItem {
                label: "Show Flaxative".to_owned(),
                activate: Box::new(|_: &mut Self| report("menu show")),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            SubMenu {
                label: "Status".to_owned(),
                submenu: vec![
                    RadioGroup {
                        selected: self.status,
                        select: Box::new(|tray: &mut Self, index| {
                            tray.status = index;
                            report(&format!("status {}", STATUSES[index]));
                        }),
                        options: STATUSES
                            .iter()
                            .map(|label| RadioItem {
                                label: (*label).to_owned(),
                                ..Default::default()
                            })
                            .collect(),
                    }
                    .into(),
                ],
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Quit Flaxative".to_owned(),
                activate: Box::new(|_: &mut Self| report("menu quit")),
                ..Default::default()
            }
            .into(),
        ]
    }

    fn watcher_online(&self) {
        report("watcher online");
    }

    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        let kind = match &reason {
            ksni::OfflineReason::No => "gone",
            ksni::OfflineReason::Error(error) => error_kind(error),
            _ => "other",
        };
        report(&format!("watcher offline {kind}"));
        // Keep running: the watcher may come (back) later.
        true
    }
}

// ---------------------------------------------------------------------------------------
// Desktop shell 21: the client's own tray (`SniTray`) on the private bus.
// ---------------------------------------------------------------------------------------

use flaxative_core::shell::{TrayAction, TrayAppearance, TrayItem, TrayModel};
use flaxative_platform::tray::icon::SIZES;
use flaxative_platform::tray::linux::SniTray;
use flaxative_platform::tray::{Tray, TrayEvent, TraySink};
use fluxer_proto::UserStatus;

/// The models the child can be told to show, by name.
fn model(name: &str) -> TrayModel {
    let action = |label: &str, action: TrayAction| TrayItem::Action {
        label: label.to_owned(),
        action,
        enabled: true,
    };
    let checked = match name {
        "idle" => Some(UserStatus::Idle),
        "no-status" => None,
        _ => Some(UserStatus::Online),
    };
    let status = TrayItem::Submenu {
        label: "Status".to_owned(),
        items: [
            ("Online", UserStatus::Online),
            ("Idle", UserStatus::Idle),
            ("Do not disturb", UserStatus::Dnd),
            ("Invisible", UserStatus::Invisible),
        ]
        .into_iter()
        .map(|(label, status)| TrayItem::Radio {
            label: label.to_owned(),
            checked: checked.as_ref() == Some(&status),
            action: TrayAction::SetStatus(status),
        })
        .collect(),
    };
    let in_voice = name.starts_with("voice");
    let mut menu = vec![
        action("Show Flaxative", TrayAction::ShowWindow),
        action("Open settings", TrayAction::OpenSettings),
        TrayItem::Separator,
        status,
    ];
    if in_voice {
        let mute = if name == "voice-muted" {
            "Unmute microphone"
        } else {
            "Mute microphone"
        };
        menu.extend([
            TrayItem::Separator,
            action(mute, TrayAction::ToggleMute),
            action("Deafen", TrayAction::ToggleDeafen),
            action("Disconnect from my_room", TrayAction::DisconnectVoice),
        ]);
    }
    menu.extend([
        TrayItem::Separator,
        TrayItem::Action {
            label: "Check for updates".to_owned(),
            action: TrayAction::CheckForUpdates,
            // Checking already (the original disables the row meanwhile).
            enabled: !in_voice,
        },
        action("Copy build info", TrayAction::CopyBuildInfo),
        TrayItem::Separator,
        action("Restart Flaxative", TrayAction::Restart),
        action("Quit Flaxative", TrayAction::Quit),
    ]);
    TrayModel {
        tooltip: match name {
            "tooltip" => "Flaxative - Unread messages".to_owned(),
            _ => "Flaxative".to_owned(),
        },
        indicator: name == "dot",
        appearance: TrayAppearance::Mono,
        menu,
        accounts: Vec::new(),
    }
}

/// The base model's rows, as the host sees them.
const BASE_LABELS: [&str; 10] = [
    "Show Flaxative",
    "Open settings",
    "---",
    "Status",
    "---",
    "Check for updates",
    "Copy build info",
    "---",
    "Restart Flaxative",
    "Quit Flaxative",
];

impl FakeHost {
    fn name_has_owner(&self, name: &str) -> bool {
        let reply = zbus::block_on(self.connection.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &name,
        ))
        .expect("NameHasOwner");
        reply.body().deserialize().expect("a boolean")
    }
}

/// What the item signals to a host: a connection that receives the item's signals, and a
/// round trip to tell when everything sent before it has arrived.
struct SignalLog {
    connection: Connection,
    messages: zbus::MessageStream,
}

impl SignalLog {
    fn new(bus: &Bus, item: &str) -> Self {
        let connection = bus.connect();
        let messages = zbus::MessageStream::from(&connection);
        let rule = format!("type='signal',sender='{item}'");
        let rule = zbus::MatchRule::try_from(rule.as_str()).expect("a match rule");
        zbus::block_on(async {
            zbus::fdo::DBusProxy::new(&connection)
                .await?
                .add_match_rule(rule)
                .await
        })
        .expect("subscribe to the item's signals");
        Self {
            connection,
            messages,
        }
    }

    /// The item's signals (member names) since the last call. The item sends them before it
    /// answers the `Get` sent here, and the bus keeps one sender's order.
    fn since_last(&mut self, item: &str) -> Vec<String> {
        let reply = zbus::block_on(self.connection.call_method(
            Some(item),
            ITEM_PATH,
            Some(PROPERTIES),
            "Get",
            &(ITEM_IFACE, "Id"),
        ))
        .expect("a round trip to the item");
        let serial = reply.header().reply_serial();
        let mut seen = Vec::new();
        loop {
            let message = zbus::block_on(self.messages.next())
                .expect("the stream is open")
                .expect("a message");
            let header = message.header();
            match header.message_type() {
                Type::MethodReturn if header.reply_serial() == serial => return seen,
                Type::Signal => {
                    let interface = header.interface().map(|i| i.as_str().to_owned());
                    if matches!(
                        interface.as_deref(),
                        Some(ITEM_IFACE | MENU_IFACE | PROPERTIES)
                    ) && let Some(member) = header.member()
                    {
                        seen.push(member.as_str().to_owned());
                    }
                }
                _ => {}
            }
        }
    }
}

/// Starts the client's tray in a child on `bus` and shows `name`; returns the child and the
/// item's bus name once the watcher has it.
fn shown(bus: &Bus, watcher: &FakeWatcher, name: &str) -> (TrayProcess, String) {
    let mut tray = TrayProcess::linux(bus);
    tray.send(&format!("set {name}"));
    tray.expect("set ok");
    let item = watcher.next_registration();
    (tray, item)
}

fn statuses(menu: &MenuNode) -> Vec<Option<i32>> {
    menu.child("Status")
        .children
        .iter()
        .map(|row| row.toggle_state)
        .collect()
}

#[test]
fn registers_with_properties() {
    let bus = Bus::start();
    let watcher = FakeWatcher::start(&bus, true);
    let host = FakeHost::new(&bus);
    host.register();
    let (mut tray, item) = shown(&bus, &watcher, "tooltip");
    tray.expect("event availability Available");
    assert!(
        item.starts_with("org.kde.StatusNotifierItem-"),
        "registered as {item:?}"
    );

    let properties = host.item_properties(&item);
    assert_eq!(string(&properties["Id"]), "flaxative");
    assert_eq!(string(&properties["Category"]), "Communications");
    assert_eq!(string(&properties["Title"]), "Aurora");
    assert_eq!(string(&properties["Status"]), "Active");
    assert_eq!(string(&properties["Menu"]), MENU_PATH);
    assert_eq!(string(&properties["IconName"]), "");
    let sizes: Vec<_> = SIZES.iter().map(|&s| (s as i32, s as i32)).collect();
    assert_eq!(pixmap_sizes(&properties["IconPixmap"]), sizes);
    // A monochrome icon on Linux: white, ARGB, with a clear margin round the glyph.
    let Variant::Array(pixmaps) = unwrap_variant(&properties["IconPixmap"]) else {
        panic!("IconPixmap is a(iiay)");
    };
    let Some(Variant::Structure(first)) = pixmaps.inner().first() else {
        panic!("a first pixmap");
    };
    let Some(Variant::Array(data)) = first.fields().get(2) else {
        panic!("its data");
    };
    let bytes: Vec<u8> = data
        .inner()
        .iter()
        .map(|byte| match byte {
            Variant::U8(byte) => *byte,
            other => panic!("not a byte: {other:?}"),
        })
        .collect();
    let mut opaque = 0;
    for (index, argb) in bytes.as_chunks::<4>().0.iter().enumerate() {
        if argb[0] > 0 {
            assert_eq!(&argb[1..], [0xff, 0xff, 0xff], "pixel {index}");
            opaque += 1;
        }
        if index < 16 {
            assert_eq!(argb[0], 0, "the top row is margin");
        }
    }
    assert!(opaque > 0);
    let Variant::Structure(tool_tip) = unwrap_variant(&properties["ToolTip"]) else {
        panic!("ToolTip is (sa(iiay)ss)");
    };
    assert!(
        matches!(tool_tip.fields().get(2), Some(Variant::Str(s)) if s.as_str() == "Flaxative - Unread messages"),
        "{tool_tip:?}"
    );
}

#[test]
fn menu_layout_matches_model() {
    let bus = Bus::start();
    let watcher = FakeWatcher::start(&bus, true);
    let host = FakeHost::new(&bus);
    host.register();
    let (mut tray, item) = shown(&bus, &watcher, "base");
    let menu = host.layout(&item);
    assert_eq!(menu.labels(), BASE_LABELS);
    assert!(menu.children.iter().all(|row| row.enabled.is_none()));

    tray.send("set voice");
    tray.expect("set ok");
    let menu = host.layout(&item);
    assert_eq!(
        menu.labels(),
        [
            "Show Flaxative",
            "Open settings",
            "---",
            "Status",
            "---",
            "Mute microphone",
            "Deafen",
            // dbusmenu reads one underscore as the access key: it is doubled.
            "Disconnect from my__room",
            "---",
            "Check for updates",
            "Copy build info",
            "---",
            "Restart Flaxative",
            "Quit Flaxative",
        ]
    );
    assert_eq!(menu.child("Check for updates").enabled, Some(false));
    assert_eq!(menu.child("Copy build info").enabled, None);
}

#[test]
fn radio_and_submenu() {
    let bus = Bus::start();
    let watcher = FakeWatcher::start(&bus, true);
    let host = FakeHost::new(&bus);
    host.register();
    let (mut tray, item) = shown(&bus, &watcher, "base");
    let menu = host.layout(&item);
    let status = menu.child("Status");
    assert_eq!(status.children_display.as_deref(), Some("submenu"));
    assert_eq!(
        status.labels(),
        ["Online", "Idle", "Do not disturb", "Invisible"]
    );
    for row in &status.children {
        assert_eq!(row.toggle_type.as_deref(), Some("radio"), "{row:?}");
    }
    assert_eq!(statuses(&menu), [Some(1), Some(0), Some(0), Some(0)]);

    tray.send("set idle");
    tray.expect("set ok");
    assert_eq!(
        statuses(&host.layout(&item)),
        [Some(0), Some(1), Some(0), Some(0)]
    );
    tray.send("set no-status");
    tray.expect("set ok");
    assert_eq!(
        statuses(&host.layout(&item)),
        [Some(0), Some(0), Some(0), Some(0)]
    );
}

#[test]
fn update_changes_only_what_changed() {
    let bus = Bus::start();
    let watcher = FakeWatcher::start(&bus, true);
    let host = FakeHost::new(&bus);
    host.register();
    let (mut tray, item) = shown(&bus, &watcher, "base");
    let mut log = SignalLog::new(&bus, &item);
    let _ = log.since_last(&item);
    let mut step = |model: &str| {
        tray.send(&format!("set {model}"));
        tray.expect("set ok");
        log.since_last(&item)
    };

    assert_eq!(step("base"), Vec::<String>::new(), "the same model again");
    assert_eq!(step("tooltip"), ["NewToolTip"]);
    assert_eq!(step("base"), ["NewToolTip"]);
    assert_eq!(step("dot"), ["NewIcon"]);
    assert_eq!(step("base"), ["NewIcon"]);
    // A radio row changes state: its properties, not the layout.
    assert_eq!(step("idle"), ["ItemsPropertiesUpdated"]);
    // New rows: a new layout.
    assert_eq!(step("voice"), ["LayoutUpdated"]);
    // A label: that row's properties.
    assert_eq!(step("voice-muted"), ["ItemsPropertiesUpdated"]);
    assert_eq!(step("voice-muted"), Vec::<String>::new());
}

#[test]
fn activate_and_click() {
    let bus = Bus::start();
    let watcher = FakeWatcher::start(&bus, true);
    let host = FakeHost::new(&bus);
    host.register();
    let (mut tray, item) = shown(&bus, &watcher, "base");

    host.activate(&item);
    tray.expect("event activate token=none");
    host.provide_token(&item, "kwin-token-1");
    host.activate(&item);
    tray.expect("event activate token=kwin-token-1");

    let menu = host.layout(&item);
    host.click(&item, menu.child("Open settings").id);
    tray.expect("event item OpenSettings");
    host.click(&item, menu.child("Status").child("Idle").id);
    tray.expect("event item SetStatus(Idle)");
    host.click(&item, menu.child("Quit Flaxative").id);
    tray.expect("event item Quit");
}

#[test]
fn availability_transitions() {
    let bus = Bus::start();
    // Reported before any icon is shown: the window rules need it first.
    let mut tray = TrayProcess::linux(&bus);
    tray.expect("event availability NoWatcher");
    let watcher = FakeWatcher::start(&bus, false);
    tray.expect("event availability NoHost");
    let host = FakeHost::new(&bus);
    host.register();
    tray.expect("event availability Available");
    // The item is registered whatever the availability; nothing changes it.
    tray.send("set base");
    tray.expect("set ok");
    let _ = watcher.next_registration();
    watcher.stop();
    tray.expect("event availability NoWatcher");
}

#[test]
fn watcher_restart_reregisters() {
    let bus = Bus::start();
    let watcher = FakeWatcher::start(&bus, true);
    let (mut tray, item) = shown(&bus, &watcher, "base");
    tray.expect("event availability Available");
    watcher.stop();
    tray.expect("event availability NoWatcher");
    let watcher = FakeWatcher::start(&bus, true);
    assert_eq!(watcher.next_registration(), item, "the same item again");
    tray.expect("event availability Available");
}

#[test]
fn remove_unregisters() {
    let bus = Bus::start();
    let watcher = FakeWatcher::start(&bus, true);
    let host = FakeHost::new(&bus);
    host.register();
    let (mut tray, item) = shown(&bus, &watcher, "base");
    assert!(host.name_has_owner(&item));

    tray.send("remove");
    tray.expect("remove ok");
    assert!(!host.name_has_owner(&item), "the item's name is given up");
    let deadline = Instant::now() + WAIT;
    while watcher.items().contains(&item) {
        assert!(Instant::now() < deadline, "the watcher still lists {item}");
        std::thread::sleep(Duration::from_millis(20));
    }

    // Shown again: a new item.
    tray.send("set base");
    tray.expect("set ok");
    let again = watcher.next_registration();
    assert_ne!(again, item);
    assert_eq!(host.layout(&again).labels(), BASE_LABELS);
}

/// `FLUXER_DESKTOP_TESTS=1` only: the tray on this desktop's own panel; a person clicks the
/// icon (or a menu row) within 60 s. Never in `cargo xtask ci`.
#[test]
fn tray_click_round_trip() {
    if std::env::var_os("FLUXER_DESKTOP_TESTS").is_none() {
        return;
    }
    let (tx, rx) = mpsc::channel();
    let sink: TraySink = Arc::new(move |event| {
        let _ = tx.send(event);
    });
    let mut tray = SniTray::new(sink);
    tray.set(&model("dot")).expect("the tray is shown");
    eprintln!("Click the Flaxative tray icon or a row of its menu within 60 s.");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(TrayEvent::Availability(availability)) => {
                eprintln!("availability: {availability:?}");
            }
            Ok(event) => {
                eprintln!("got {event:?}");
                break;
            }
            Err(_) => panic!("no click within 60 s"),
        }
    }
    tray.remove();
}

/// The client's tray, in the child process [`TrayProcess::linux`] starts. Does nothing in a
/// plain test run.
#[test]
fn linux_tray_side() {
    if std::env::var_os(CHILD).is_none() || std::env::var(MODE).as_deref() != Ok("linux") {
        return;
    }
    let sink: TraySink = Arc::new(|event| report(&describe(&event)));
    let mut tray = SniTray::new(sink);
    for line in std::io::stdin().lines() {
        let Ok(line) = line else { break };
        match line.split_once(' ') {
            Some(("set", name)) => match tray.set(&model(name)) {
                Ok(()) => report("set ok"),
                Err(error) => report(&format!("set error {error}")),
            },
            _ if line == "remove" => {
                tray.remove();
                report("remove ok");
            }
            _ => report(&format!("unknown command {line:?}")),
        }
    }
    drop(tray);
}

/// A tray event as a report line. The token is printed here only because it is a test's.
fn describe(event: &TrayEvent) -> String {
    match event {
        TrayEvent::Activate { token } => format!(
            "event activate token={}",
            token.as_ref().map_or("none", |token| token.as_str())
        ),
        TrayEvent::ShowRequested => "event show".to_owned(),
        TrayEvent::Item(action) => format!("event item {action:?}"),
        TrayEvent::Availability(availability) => format!("event availability {availability:?}"),
    }
}
