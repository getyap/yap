//! Reads the text around the caret of the focused app through AT-SPI2, the desktop's accessibility
//! service, so that dictated text can be spaced and capitalized to fit.
//!
//! Apps only answer while accessibility is enabled (`org.a11y.Status.IsEnabled`). Turning it on
//! slows down every app, so Yap leaves that to the user and waits for a D-Bus signal instead.
//! Anything unexpected means "unknown", and the text is pasted as it is.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use zbus::zvariant::{DynamicType, OwnedValue, Structure};
use zbus::{Connection, Message, message::Type};

const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const TEXT: &str = "org.a11y.atspi.Text";

const STATE_EDITABLE: u32 = 7;
const STATE_FOCUSED: u32 = 12;
const ROLE_PASSWORD_TEXT: u32 = 40;

const CHARS_BEFORE: i32 = 32;
const CHARS_AFTER: i32 = 16;
/// Stands for an embedded object, such as a paragraph of a web page's editor.
const OBJECT_REPLACEMENT: char = '\u{FFFC}';

/// Text before and after the caret or selection.
pub type Surroundings = (Option<String>, Option<String>);

#[zbus::proxy(
    interface = "org.a11y.Bus",
    default_service = "org.a11y.Bus",
    default_path = "/org/a11y/bus"
)]
trait A11yBus {
    fn get_address(&self) -> zbus::Result<String>;
}

#[zbus::proxy(
    interface = "org.a11y.Status",
    default_service = "org.a11y.Bus",
    default_path = "/org/a11y/bus"
)]
trait A11yStatus {
    #[zbus(property)]
    fn is_enabled(&self) -> zbus::Result<bool>;
}

#[zbus::proxy(
    interface = "org.a11y.atspi.Registry",
    default_service = "org.a11y.atspi.Registry",
    default_path = "/org/a11y/atspi/registry"
)]
trait Registry {
    fn register_event(&self, event: &str) -> zbus::Result<()>;
}

/// Whether apps currently describe their text fields to other programs.
pub async fn is_enabled() -> bool {
    async {
        let conn = Connection::session().await?;
        A11yStatusProxy::new(&conn).await?.is_enabled().await
    }
    .await
    .unwrap_or(false)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Object {
    app: String,
    path: String,
}

/// Follows which object has the keyboard focus.
#[derive(Default)]
struct Focus {
    object: Option<Object>,
    /// The object's window is in the background. Whatever is in front may not support AT-SPI2, in
    /// which case nothing else says that the focus moved.
    in_background: bool,
}

impl Focus {
    fn focus_changed(&mut self, object: Object, focused: bool) {
        if focused {
            self.object = Some(object);
            self.in_background = false;
        } else if self.object.as_ref() == Some(&object) {
            self.object = None;
        }
    }

    fn window_changed(&mut self, app: &str, active: bool) {
        let same_app = self.object.as_ref().is_some_and(|object| object.app == app);
        if active {
            self.in_background = !same_app;
        } else if same_app {
            self.in_background = true;
        }
    }

    fn current(&self) -> Option<&Object> {
        self.object.as_ref().filter(|_| !self.in_background)
    }
}

#[derive(Default)]
struct Shared {
    /// Connection to the accessibility bus while accessibility is on.
    bus: Mutex<Option<Connection>>,
    focus: Mutex<Focus>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps track of the focused text field until dropped.
pub struct FocusWatcher {
    shared: Arc<Shared>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FocusWatcher {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FocusWatcher {
    pub fn spawn() -> Self {
        let shared = Arc::<Shared>::default();
        let task = tokio::spawn({
            let shared = Arc::clone(&shared);
            async move {
                // Failing means that this desktop has no accessibility service.
                let _ = follow_status(&shared).await;
                *lock(&shared.bus) = None;
            }
        });
        Self { shared, task }
    }

    /// Reads the text next to the caret. `None` if the focused app doesn't tell in time.
    pub async fn read_surrounding_text(&self, timeout: Duration) -> Option<Surroundings> {
        let bus = lock(&self.shared.bus).clone()?;
        let object = lock(&self.shared.focus).current()?.clone();
        tokio::time::timeout(timeout, read(&bus, &object))
            .await
            .ok()?
    }
}

/// Watches the focus whenever accessibility is on. Sleeps on a D-Bus signal while it is off.
async fn follow_status(shared: &Shared) -> zbus::Result<()> {
    let session = Connection::session().await?;
    let status = A11yStatusProxy::new(&session).await?;
    let mut changes = status.receive_is_enabled_changed().await;
    let mut enabled = status.is_enabled().await?;
    loop {
        if enabled {
            let mut focus = std::pin::pin!(follow_focus(&session, shared));
            while enabled {
                tokio::select! {
                    // The accessibility bus is gone. Wait for the status to change again.
                    _ = &mut focus => break,
                    change = changes.next() => match change {
                        Some(change) => enabled = change.get().await?,
                        None => return Ok(()),
                    },
                }
            }
            *lock(&shared.bus) = None;
            *lock(&shared.focus) = Focus::default();
        }
        let Some(change) = changes.next().await else {
            return Ok(());
        };
        enabled = change.get().await?;
    }
}

async fn follow_focus(session: &Connection, shared: &Shared) -> zbus::Result<()> {
    let address = A11yBusProxy::new(session).await?.get_address().await?;
    let bus = zbus::connection::Builder::address(address.as_str())?
        .build()
        .await?;
    let dbus = zbus::fdo::DBusProxy::new(&bus).await?;
    let mut events = zbus::MessageStream::from(&bus);
    for rule in [
        "type='signal',interface='org.a11y.atspi.Event.Object',member='StateChanged',arg0='focused'",
        "type='signal',interface='org.a11y.atspi.Event.Window',member='Activate'",
        "type='signal',interface='org.a11y.atspi.Event.Window',member='Deactivate'",
    ] {
        dbus.add_match_rule(rule.try_into()?).await?;
    }
    // Apps only send events that someone registered for.
    let registry = RegistryProxy::new(&bus).await?;
    for event in [
        "object:state-changed:focused",
        "window:activate",
        "window:deactivate",
    ] {
        registry.register_event(event).await?;
    }
    *lock(&shared.bus) = Some(bus);
    while let Some(message) = events.next().await {
        if let Some((object, event)) = parse_event(&message?) {
            let mut focus = lock(&shared.focus);
            match event {
                FocusEvent::Object(focused) => focus.focus_changed(object, focused),
                FocusEvent::Window(active) => focus.window_changed(&object.app, active),
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusEvent {
    Object(bool),
    Window(bool),
}

fn parse_event(message: &Message) -> Option<(Object, FocusEvent)> {
    if message.message_type() != Type::Signal {
        return None;
    }
    let header = message.header();
    let object = Object {
        app: header.sender()?.to_string(),
        path: header.path()?.to_string(),
    };
    let event = match header.member()?.as_str() {
        "Activate" => FocusEvent::Window(true),
        "Deactivate" => FocusEvent::Window(false),
        "StateChanged" => {
            let body = message.body();
            // The arguments after these two differ between AT-SPI2 versions.
            let body: Structure = body.deserialize().ok()?;
            let [state, on, ..] = body.fields() else {
                return None;
            };
            if <&str>::try_from(state).ok()? != "focused" {
                return None;
            }
            FocusEvent::Object(i32::try_from(on).ok()? != 0)
        }
        _ => return None,
    };
    Some((object, event))
}

async fn read(bus: &Connection, object: &Object) -> Option<Surroundings> {
    let (states, role, caret, length, selections) = tokio::join!(
        call::<Vec<u32>>(bus, object, ACCESSIBLE, "GetState", &()),
        call::<u32>(bus, object, ACCESSIBLE, "GetRole", &()),
        property(bus, object, "CaretOffset"),
        property(bus, object, "CharacterCount"),
        call::<i32>(bus, object, TEXT, "GetNSelections", &()),
    );
    let states = states?;
    if !has_state(&states, STATE_FOCUSED)
        || !has_state(&states, STATE_EDITABLE)
        || role? == ROLE_PASSWORD_TEXT
    {
        return None;
    }
    let caret = caret?;
    // Pasting replaces the selection, so look at what surrounds it instead of the caret.
    let selection = match selections {
        Some(1..) => call::<(i32, i32)>(bus, object, TEXT, "GetSelection", &(0i32,)).await,
        _ => None,
    };
    let (before, after) = context_ranges(caret, length?, selection)?;
    let (before, after) = tokio::join!(text(bus, object, before), text(bus, object, after));
    let (before, after) = (before?, after?);
    // The real text is in a child object, and may well end right there.
    if before.ends_with(OBJECT_REPLACEMENT) || after.starts_with(OBJECT_REPLACEMENT) {
        return None;
    }
    Some((Some(before), Some(after)))
}

fn has_state(states: &[u32], state: u32) -> bool {
    states
        .get(state as usize / 32)
        .is_some_and(|bits| bits & (1 << (state % 32)) != 0)
}

type TextRange = (i32, i32);

/// The parts of a text of `length` characters to read before and after the caret or selection.
fn context_ranges(
    caret: i32,
    length: i32,
    selection: Option<TextRange>,
) -> Option<(TextRange, TextRange)> {
    let (a, b) = selection.unwrap_or((caret, caret));
    let (start, end) = (a.min(b), a.max(b));
    if start < 0 || end > length {
        return None;
    }
    Some((
        ((start - CHARS_BEFORE).max(0), start),
        (end, end.saturating_add(CHARS_AFTER).min(length)),
    ))
}

async fn text(bus: &Connection, object: &Object, (start, end): TextRange) -> Option<String> {
    if start == end {
        return Some(String::new());
    }
    call(bus, object, TEXT, "GetText", &(start, end)).await
}

async fn property(bus: &Connection, object: &Object, name: &str) -> Option<i32> {
    let interface = "org.freedesktop.DBus.Properties";
    let value: OwnedValue = call(bus, object, interface, "Get", &(TEXT, name)).await?;
    i32::try_from(&value).ok()
}

async fn call<R>(
    bus: &Connection,
    object: &Object,
    interface: &str,
    method: &str,
    args: &(impl serde::Serialize + DynamicType),
) -> Option<R>
where
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    let reply = bus
        .call_method(
            Some(object.app.as_str()),
            object.path.as_str(),
            Some(interface),
            method,
            args,
        )
        .await
        .ok()?;
    reply.body().deserialize().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(app: &str) -> Object {
        Object {
            app: app.into(),
            path: "/org/a11y/atspi/accessible/1".into(),
        }
    }

    #[test]
    fn reads_up_to_32_characters_before_and_16_after() {
        assert_eq!(context_ranges(0, 0, None), Some(((0, 0), (0, 0))));
        assert_eq!(context_ranges(5, 11, None), Some(((0, 5), (5, 11))));
        assert_eq!(context_ranges(100, 500, None), Some(((68, 100), (100, 116))));
        // A selection counts from its ends, whichever way it was made.
        assert_eq!(context_ranges(40, 60, Some((40, 50))), Some(((8, 40), (50, 60))));
        assert_eq!(context_ranges(40, 60, Some((50, 40))), Some(((8, 40), (50, 60))));
        // No caret, or an app that contradicts itself.
        assert_eq!(context_ranges(-1, 10, None), None);
        assert_eq!(context_ranges(11, 10, None), None);
    }

    #[test]
    fn forgets_the_focus_while_another_window_is_in_front() {
        let mut focus = Focus::default();
        assert_eq!(focus.current(), None);
        focus.focus_changed(object(":1.5"), true);
        assert_eq!(focus.current(), Some(&object(":1.5")));

        // Switching to an app without AT-SPI2 support and back.
        focus.window_changed(":1.5", false);
        assert_eq!(focus.current(), None);
        focus.window_changed(":1.5", true);
        assert_eq!(focus.current(), Some(&object(":1.5")));

        // Another app comes to the front before saying what has the focus.
        focus.window_changed(":1.6", true);
        assert_eq!(focus.current(), None);
        focus.focus_changed(object(":1.6"), true);
        assert_eq!(focus.current(), Some(&object(":1.6")));

        // Late news about the first app changes nothing.
        focus.focus_changed(object(":1.5"), false);
        focus.window_changed(":1.5", false);
        assert_eq!(focus.current(), Some(&object(":1.6")));
        focus.focus_changed(object(":1.6"), false);
        assert_eq!(focus.current(), None);
    }

    #[test]
    fn reads_states_from_both_words() {
        assert!(has_state(&[1 << 12, 0], STATE_FOCUSED));
        assert!(!has_state(&[1 << 7, 0], STATE_FOCUSED));
        assert!(has_state(&[0, 1 << 1], 33));
        assert!(!has_state(&[], STATE_FOCUSED));
    }

    #[tokio::test]
    async fn no_accessibility_bus_means_no_context() {
        let watcher = FocusWatcher {
            shared: Arc::default(),
            task: tokio::spawn(async {}),
        };
        lock(&watcher.shared.focus).focus_changed(object(":1.5"), true);
        let read = watcher.read_surrounding_text(Duration::from_millis(80));
        assert_eq!(read.await, None);
    }
}
