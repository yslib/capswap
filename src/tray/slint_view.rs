//! Slint owns the event loop, tray registration and window. The presenter
//! decides which rows can be changed and forwards user intent to the application.
use super::{Authorization, Backend, Event, Panel, Presenter};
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
        restart-required: bool,
        swapped: bool,
    }

    export component KeyboardPanel inherits Window {
        title: "Capswap";
        icon: @image-url("capswap.svg");
        width: 396px;
        height: content.preferred-height;
        in property <[DeviceRow]> devices;
        in property <string> notice;
        in property <bool> offer-verification;
        callback toggle(string);
        callback verify();
        callback quit();

        content := VerticalLayout {
            padding: 18px;
            spacing: 14px;
            Text { text: "Caps Lock ⇄ Left Ctrl"; font-size: 17px; font-weight: 600; }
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
                            enabled: !device.restart-required;
                            in property <bool> observed: device.swapped;
                            checked: self.observed;
                            // A tap requests a change. Only fresh device data can confirm one.
                            changed observed => { self.checked = self.observed; }
                            toggled => {
                                self.checked = self.observed;
                                root.toggle(device.id);
                            }
                        }
                    }
                    if root.notice != "" : Text { text: root.notice; wrap: word-wrap; }
                }
            }
            Rectangle { height: 1px; background: Palette.border; }
            HorizontalLayout {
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
    let devices = panel
        .rows
        .iter()
        .map(|row| DeviceRow {
            id: row.id.as_str().into(),
            label: row.label.as_str().into(),
            detail: row.detail.as_str().into(),
            verified: row.checked.is_some(),
            restart_required: row.restart_required,
            swapped: row.checked.unwrap_or(false),
        })
        .collect::<Vec<_>>();
    window.set_devices(ModelRc::new(VecModel::from(devices)));
    window.set_notice(panel.notice.as_str().into());
    window.set_offer_verification(panel.offer_verification);
}

pub(super) fn run(
    presenter: Presenter<impl Backend + 'static, impl Authorization + 'static>,
) -> io::Result<()> {
    let error = |e: slint::PlatformError| io::Error::other(e.to_string());
    let window = KeyboardPanel::new().map_err(error)?;
    let tray = TrayIcon::new().map_err(error)?;
    let weak = window.as_weak();
    let state = RefCell::new(presenter);
    let dispatch = Rc::new(move |event| {
        let Some(window) = weak.upgrade() else { return };
        let open = matches!(event, Event::Open);
        let mut presenter = state.borrow_mut();
        if presenter.step(event) {
            render(&window, &presenter.panel);
        }
        if open && let Err(e) = window.show() {
            eprintln!("capswap: {e}");
        }
    });
    tray.on_open_panel({
        let dispatch = dispatch.clone();
        move || dispatch(Event::Open)
    });
    tray.on_refresh({
        let dispatch = dispatch.clone();
        move || dispatch(Event::Refresh)
    });
    window.on_verify({
        let dispatch = dispatch.clone();
        move || dispatch(Event::Verify)
    });
    window.on_toggle(move |id| dispatch(Event::Toggle(id.to_string())));
    window.on_quit(|| {
        let _ = slint::quit_event_loop();
    });
    slint::run_event_loop().map_err(error)
}
