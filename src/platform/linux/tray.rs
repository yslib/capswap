// On Linux, Slint retries a lost watcher but not a failed first registration.
// Subscribe before probing so a panel starting during login cannot be missed.
pub(crate) fn wait_for_tray() -> zbus::Result<()> {
    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    let bus = zbus::blocking::Connection::session()?;
    let dbus = zbus::blocking::fdo::DBusProxy::new(&bus)?;
    let mut changes = dbus.receive_name_owner_changed_with_args(&[(0, WATCHER)])?;
    while !dbus.name_has_owner(WATCHER.try_into()?)? {
        if changes.next().is_none() {
            return Err(zbus::Error::Failure("tray watcher disconnected".into()));
        }
    }
    Ok(())
}
