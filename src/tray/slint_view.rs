//! Slint owns the event loop, tray registration and window. The presenter
//! decides which rows can be changed and forwards user intent to the application.
use super::{Authorization, Backend, Event, Panel, Presenter};
use crate::model::state_label;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{cell::RefCell, io, rc::Rc};

slint::slint! {
    #[edition = "1.19"]
    import { Button, Palette, ScrollView, Switch } from "std-widgets.slint";

    export component TrayIcon inherits SystemTrayIcon {
        title: "Capswap";
        tooltip: "Capswap";
        icon: @image-url("capswap.svg");
        callback refresh();
        callback open-panel();
        clicked => { root.open-panel(); }
        Timer { interval: 1s; running: true; triggered => { root.refresh(); } }
    }

    export struct DeviceRow {
        id: string,
        label: string,
        detail: string,
        verified: bool,
        read-only: bool,
        swapped: bool,
        shared: bool,
    }

    export component KeyboardPanel inherits Window {
        title: "Capswap";
        icon: @image-url("capswap.svg");
        width: 396px;
        height: content.preferred-height;
        in property <[DeviceRow]> devices;
        in property <string> notice;
        in property <string> save-label;
        in property <bool> offer-verification;
        in property <bool> switchable;
        in property <bool> can-link;
        in property <bool> linked;
        in property <bool> choosing;
        in property <bool> can-retry;
        in property <bool> can-expand;
        in property <bool> expanded;
        callback link(bool);
        callback choose(bool);
        callback cancel();
        callback toggle-all();
        callback save-for-restart();
        callback retry();
        callback details();
        callback toggle(string);
        callback verify();
        callback quit();

        content := VerticalLayout {
            padding: 18px;
            spacing: 14px;
            Text { text: "Caps Lock ⇄ Left Ctrl"; font-size: 17px; font-weight: 600; }
            if root.switchable : HorizontalLayout {
                spacing: 4px;
                Button {
                    text: "Independent";
                    horizontal-stretch: 1;
                    checked: !root.linked;
                    clicked => { root.link(false); }
                }
                Button {
                    text: "Linked";
                    horizontal-stretch: 1;
                    checked: root.linked;
                    enabled: root.can-link || root.linked;
                    clicked => { root.link(true); }
                }
            }
            if root.choosing : VerticalLayout {
                spacing: 10px;
                Text { text: "Swap keys on all keyboards?"; font-weight: 600; }
                Text {
                    text: "New keyboards follow while Capswap is running. Unlinking keeps the current mapping.";
                    font-size: 12px;
                    opacity: 0.72;
                    wrap: word-wrap;
                }
                HorizontalLayout {
                    spacing: 8px;
                    Button { text: "Cancel"; clicked => { root.cancel(); } }
                    Rectangle { horizontal-stretch: 1; }
                    Button { text: "All off"; clicked => { root.choose(false); } }
                    Button { text: "All on"; clicked => { root.choose(true); } }
                }
            }
            ScrollView {
                height: min(rows.preferred-height, 300px);
                horizontal-scrollbar-policy: always-off;
                content-width: self.visible-width;
                content-height: rows.preferred-height;
                rows := VerticalLayout {
                    width: parent.visible-width;
                    // Leave room for overlay scrollbars over long device lists.
                    padding-right: 10px;
                    spacing: 14px;
                    for device in root.devices : HorizontalLayout {
                        spacing: 14px;
                        VerticalLayout {
                            spacing: 4px;
                            horizontal-stretch: 1;
                            Text { text: device.label; wrap: word-wrap; }
                            if device.detail != "" : Text {
                                text: device.detail;
                                wrap: word-wrap;
                                opacity: 0.72;
                                font-size: 12px;
                            }
                        }
                        if device.verified : Switch {
                            accessible-label: device.label;
                            enabled: !device.read-only;
                            in property <bool> observed: device.swapped;
                            checked: self.observed;
                            // A tap requests a change. Only fresh device data can confirm one.
                            changed observed => { self.checked = self.observed; }
                            toggled => {
                                self.checked = self.observed;
                                if device.shared {
                                    root.toggle-all();
                                } else {
                                    root.toggle(device.id);
                                }
                            }
                        }
                    }
                    if root.notice != "" : Text { text: root.notice; wrap: word-wrap; }
                }
            }
            Rectangle { height: 1px; background: Palette.border; }
            HorizontalLayout {
                if root.can-expand : Button {
                    text: root.expanded ? "Hide keyboards" : "Show keyboards";
                    clicked => { root.details(); }
                }
                if root.can-retry : Button {
                    text: "Reapply to all";
                    clicked => { root.retry(); }
                }
                if root.save-label != "" : Button {
                    text: root.save-label;
                    clicked => { root.save-for-restart(); }
                }
                if root.offer-verification : Button {
                    text: "Verify keyboard state…";
                    clicked => { root.verify(); }
                }
                Rectangle { horizontal-stretch: 1; }
                Button { text: "Quit"; clicked => { root.quit(); } }
            }
        }
    }
}

fn render(window: &KeyboardPanel, panel: &Panel) {
    let mut devices = Vec::new();
    let group = panel.group.as_ref();
    if let Some(group) = group {
        devices.push(DeviceRow {
            label: "All keyboards".into(),
            detail: group.detail.as_str().into(),
            verified: group.checked.is_some(),
            swapped: group.checked.unwrap_or(false),
            read_only: group.read_only,
            shared: true,
            ..DeviceRow::default()
        });
    }
    if !panel.choosing && group.is_none_or(|g| g.expanded) {
        for row in &panel.rows {
            let mut label = row.label.clone();
            if group.is_some()
                && let Some(value) = row.checked
            {
                label.push_str(" · ");
                label.push_str(state_label(value));
            }
            devices.push(DeviceRow {
                id: row.id.as_str().into(),
                label: label.into(),
                detail: row.detail.as_str().into(),
                verified: group.is_none() && row.checked.is_some(),
                read_only: row.read_only,
                swapped: row.checked.unwrap_or(false),
                shared: false,
            });
        }
    }
    window.set_switchable(panel.switchable);
    window.set_can_link(panel.can_link);
    window.set_linked(group.is_some());
    window.set_choosing(panel.choosing);
    window.set_can_retry(group.is_some_and(|g| g.retry.is_some()));
    window.set_can_expand(group.is_some_and(|g| g.show_details_button));
    window.set_expanded(group.is_some_and(|g| g.expanded));
    window.set_devices(ModelRc::new(VecModel::from(devices)));
    window.set_notice(panel.notice.as_str().into());
    window.set_save_label(
        match panel.save_for_restart {
            Some(true) => "Turn on after restart",
            Some(false) => "Turn off after restart",
            None => "",
        }
        .into(),
    );
    window.set_offer_verification(panel.offer_verification);
}

pub(super) fn run(
    presenter: Presenter<impl Backend + 'static, impl Authorization + 'static>,
    tray_created: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let error = |e: slint::PlatformError| io::Error::other(e.to_string());
    let tray = TrayIcon::new().map_err(error)?;
    tray_created()?;
    let state = RefCell::new(presenter);
    // Wayland destroys the native window on hide. Reusing the Slint component
    // can lose its fixed size constraints on the next show. Keep only a weak
    // handle while the tray owns the session, including when the panel is shut.
    let active = Rc::new(RefCell::new(slint::Weak::<KeyboardPanel>::default()));
    let dispatch = Rc::new({
        let active = active.clone();
        move |event| {
            let mut presenter = state.borrow_mut();
            let opening = matches!(event, Event::Open);
            let changed = presenter.step(event);
            if (changed || opening)
                && let Some(window) = active.borrow().upgrade()
            {
                render(&window, &presenter.panel);
            }
        }
    });
    tray.on_refresh({
        let dispatch = dispatch.clone();
        move || dispatch(Event::Refresh)
    });
    tray.on_open_panel(move || {
        let current = active
            .borrow()
            .upgrade()
            .filter(|w| w.window().is_visible());
        let window = if let Some(window) = current {
            window
        } else {
            let window = match KeyboardPanel::new() {
                Ok(window) => window,
                Err(e) => {
                    eprintln!("capswap: {e}");
                    return;
                }
            };
            bind_panel(&window, dispatch.clone());
            *active.borrow_mut() = window.as_weak();
            window
        };
        dispatch(Event::Open);
        if let Err(e) = window.show() {
            eprintln!("capswap: {e}");
        }
    });
    slint::run_event_loop().map_err(error)
}

fn bind_panel(window: &KeyboardPanel, dispatch: Rc<impl Fn(Event) + 'static>) {
    window.on_link({
        let dispatch = dispatch.clone();
        move |link| dispatch(if link { Event::Link } else { Event::Unlink })
    });
    window.on_choose({
        let dispatch = dispatch.clone();
        move |value| dispatch(Event::Choose(value))
    });
    window.on_cancel({
        let dispatch = dispatch.clone();
        move || dispatch(Event::Cancel)
    });
    window.on_toggle_all({
        let dispatch = dispatch.clone();
        move || dispatch(Event::ToggleAll)
    });
    window.on_save_for_restart({
        let dispatch = dispatch.clone();
        move || dispatch(Event::SaveForRestart)
    });
    window.on_retry({
        let dispatch = dispatch.clone();
        move || dispatch(Event::Retry)
    });
    window.on_details({
        let dispatch = dispatch.clone();
        move || dispatch(Event::Details)
    });
    window.on_verify({
        let dispatch = dispatch.clone();
        move || dispatch(Event::Verify)
    });
    window.on_toggle(move |id| dispatch(Event::Toggle(id.to_string())));
    window.on_quit(|| {
        let _ = slint::quit_event_loop();
    });
}
