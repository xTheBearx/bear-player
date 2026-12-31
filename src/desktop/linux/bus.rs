//! Drive MPRIS notifications and track changes of desktop tray ownership.
use super::*;
/// What the thread of the bus wakes up for.
enum Task {
    Tell(Option<i64>, Option<State>),
    /// Another program shows the tray from now on, or none.
    Host(String),
    End,
}
async fn task(shared: &Shared, hosts: &mut MessageStream) -> Task {
    poll_fn(|context| {
        let mut desk = shared.desk();
        if desk.over {
            return Poll::Ready(Task::End);
        }
        if desk.seeked.is_some() || desk.changed.is_some() {
            return Poll::Ready(Task::Tell(desk.seeked.take(), desk.changed.take()));
        }
        desk.waker = Some(context.waker().clone());
        drop(desk);
        match Pin::new(&mut *hosts).poll_next(context) {
            Poll::Ready(Some(Ok(message))) => {
                let body = message.body();
                let names = body.deserialize::<(&str, &str, &str)>();
                Poll::Ready(Task::Host(names.map_or("", |n| n.2).into()))
            }
            Poll::Ready(Some(Err(_))) => Poll::Ready(Task::Host(String::new())),
            Poll::Ready(None) => Poll::Ready(Task::End),
            Poll::Pending => Poll::Pending,
        }
    })
    .await
}
/// The answer does not matter, and a tray that hangs must not stop this.
async fn register(bus: &Connection, host: &str) -> zbus::Result<()> {
    let call = Message::method_call("/StatusNotifierWatcher", "RegisterStatusNotifierItem")
        .destination(host)
        .interface(WATCHER)
        .with_flags(Flags::NO_REPLY_EXPECTED)
        .build(&ITEM)?;
    bus.send(&call).await
}

async fn connect(shared: &Shared) -> zbus::Result<Connection> {
    let bus = Builder::session()
        // In the order in which they were made.
        .serve_calls_sequentially(true)
        .serve_at(PATH, Root(shared.clone()))
        .serve_at(PATH, Transport(shared.clone()))
        .serve_at(ITEM, Tray(shared.clone()))
        .build()
        .await?;
    // A second player waits for the name until the first one ends.
    bus.request_name_with_flags(NAME, RequestNameFlags::empty())
        .await?;

    Ok(bus)
}
async fn watch_tray(bus: &Connection) -> zbus::Result<(MessageStream, String)> {
    // The tray may start later than the player, or anew. Each one is told once.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BUS)
        .interface(BUS)
        .member("NameOwnerChanged")
        .arg(0, WATCHER)
        .build()?;
    let hosts = MessageStream::for_match_rule(rule, bus, None).await?;
    let reply = bus
        .call_method(
            Some(BUS),
            "/org/freedesktop/DBus",
            Some(BUS),
            "GetNameOwner",
            &WATCHER,
        )
        .await;
    let host = reply
        .ok()
        .and_then(|m| m.body().deserialize::<String>().ok())
        .unwrap_or_default();
    if !host.is_empty() {
        register(bus, &host).await?
    }

    Ok((hosts, host))
}
async fn notify(bus: &Connection, seeked: Option<i64>, changed: Option<State>) -> zbus::Result<()> {
    if let Some(position) = seeked {
        let none = None::<&str>;
        bus.emit_signal(none, PATH, PLAYER, "Seeked", &position)
            .await?
    }
    if let Some(state) = changed {
        let none = None::<&str>;
        let body = (PLAYER, changes(&state), Vec::<&str>::new());
        let properties = "org.freedesktop.DBus.Properties";
        bus.emit_signal(none, PATH, properties, "PropertiesChanged", &body)
            .await?
    }

    Ok(())
}
pub(super) async fn serve(shared: &Shared) -> zbus::Result<()> {
    let bus = connect(shared).await?;
    let (mut hosts, mut host) = watch_tray(&bus).await?;
    loop {
        match task(shared, &mut hosts).await {
            Task::Tell(seeked, changed) => notify(&bus, seeked, changed).await?,
            Task::Host(new) => {
                if !new.is_empty() && new != host {
                    register(&bus, &new).await?
                }
                host = new
            }
            Task::End => break,
        }
    }
    drop(hosts);
    // After the answers that are still on their way.
    bus.graceful_shutdown().await;
    Ok(())
}
