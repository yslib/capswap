//! Access the individual HID services, never the global event system property.
use super::super::{fingerprint, usable_serial};
use super::{Device, Layer, Service, keymap::KeyMap, saved};
use crate::model::Mapping;
use objc2_core_foundation::{CFBoolean, CFNumber, CFRetained, CFString, CFType};
use objc2_io_kit::{IOHIDEventSystemClient, IOHIDServiceClient};
use std::io;

const MODIFIERS: &str = "HIDKeyboardModifierMappingPairs";
const USER_MAP: &str = "UserKeyMapping";

pub(super) struct Hid {
    preference: Option<String>,
    service: CFRetained<IOHIDServiceClient>,
    // The service clients belong to the event system connection.
    _client: CFRetained<IOHIDEventSystemClient>,
}

fn number(value: &CFType) -> Option<i64> {
    value.downcast_ref::<CFNumber>()?.as_i64()
}

fn flag(value: &CFType) -> bool {
    value
        .downcast_ref::<CFBoolean>()
        .is_some_and(CFBoolean::as_bool)
        || number(value).is_some_and(|n| n != 0)
}

fn label(name: &str) -> String {
    name.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

// A consumer-control interface can also conform to the keyboard usage
// (e.g. HHKB-Hybrid). Only touch the primary keyboard service.
fn primary_keyboard(page: Option<i64>, usage: Option<i64>) -> bool {
    (page, usage) == (Some(1), Some(6))
}

pub(super) fn discover() -> io::Result<Vec<Device<Hid>>> {
    let client = IOHIDEventSystemClient::new_simple_client(None);
    let services = client
        .services()
        .ok_or_else(|| io::Error::other("cannot list HID services"))?;
    // SAFETY: IOHIDEventSystemClientCopyServices returns an array of service clients.
    let services = unsafe { services.cast_unchecked::<IOHIDServiceClient>() };
    let mut devices = Vec::new();
    for service in services.iter().filter(|s| s.conforms_to(1, 6)) {
        let prop = |key| service.property(&CFString::from_str(key));
        let integer = |key| prop(key).as_deref().and_then(number);
        if !primary_keyboard(integer("PrimaryUsagePage"), integer("PrimaryUsage")) {
            continue;
        }
        let text = |key| Some(prop(key)?.downcast_ref::<CFString>()?.to_string());
        let transport = text("Transport").unwrap_or_default();
        if prop("HIDVirtualDevice").as_deref().is_some_and(flag)
            || transport.eq_ignore_ascii_case("virtual")
        {
            continue;
        }
        let registry = number(&service.registry_id())
            .ok_or_else(|| io::Error::other("missing keyboard registry ID"))?;
        let built_in = prop("Built-In").as_deref().is_some_and(flag);
        let id = identifier(
            built_in,
            integer("VendorID"),
            integer("ProductID"),
            integer("LocationID"),
            text("SerialNumber").as_deref(),
            registry,
        );
        let name = text("Product")
            .map(|s| label(&s))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "HID keyboard".into());
        devices.push(Device {
            id,
            name,
            instance: format!("{registry:x}"),
            service: Hid {
                preference: saved::key(&service),
                service,
                _client: client.clone(),
            },
        });
    }
    devices.sort_by(|a, b| (&a.id, &a.instance).cmp(&(&b.id, &b.instance)));
    Ok(devices)
}

fn identifier(
    built_in: bool,
    vendor: Option<i64>,
    product: Option<i64>,
    location: Option<i64>,
    serial: Option<&str>,
    registry: i64,
) -> String {
    let session = || format!("session:{registry:x}");
    let (Some(vendor), Some(product)) = (vendor.filter(|&v| v > 0), product) else {
        return session();
    };
    let model = format!("{vendor:04x}:{product:04x}");
    if built_in {
        return format!("builtin:{model}");
    }
    if let Some(location) = location.filter(|&n| n != 0) {
        return format!("hid:{model}:{location:08x}");
    }
    if let Some(serial) = serial.map(str::trim).filter(|s| usable_serial(s)) {
        return format!("hid:{model}:serial:{}", fingerprint(serial));
    }
    session()
}

impl Hid {
    fn preference(&self) -> io::Result<&str> {
        self.preference
            .as_deref()
            .ok_or_else(|| io::Error::other("macOS Modifier Keys preference key unavailable"))
    }

    fn map(&self, key: &str) -> io::Result<KeyMap> {
        self.service
            .property(&CFString::from_str(key))
            .as_deref()
            .map(KeyMap::parse)
            .transpose()
            .map(Option::unwrap_or_default)
    }
}

impl Service for Hid {
    fn preference_key(&self) -> Option<&str> {
        self.preference.as_deref()
    }

    fn read(&self, layer: Layer) -> io::Result<Option<KeyMap>> {
        if layer == Layer::Saved {
            return saved::read(self.preference()?);
        }
        let modifiers = self.map(MODIFIERS)?;
        // The HID filter applies UserKeyMapping after the modifier table.
        // Never stack a second swap on top of an existing hidutil mapping.
        if self.map(USER_MAP)?.mapping() != Mapping::Normal {
            return Err(io::Error::other(
                "conflicting UserKeyMapping for Caps Lock or Left Ctrl",
            ));
        }
        if self
            .service
            .property(&CFString::from_str("PrimaryUsage"))
            .as_deref()
            .and_then(number)
            != Some(6)
        {
            return Err(io::Error::other("HID keyboard unavailable"));
        }
        Ok(Some(modifiers))
    }

    fn write(&self, layer: Layer, map: Option<&KeyMap>) -> io::Result<()> {
        if layer == Layer::Saved {
            return saved::write(self.preference()?, map);
        }
        let key = CFString::from_str(MODIFIERS);
        let property = map
            .ok_or_else(|| io::Error::other("missing HID modifier array"))?
            .property();
        // SAFETY: HIDKeyboardModifierMappingPairs takes an array of HID dictionaries.
        if unsafe { self.service.set_property(&key, &property) } {
            Ok(())
        } else {
            Err(io::Error::other("macOS rejected the HID modifier change"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composite_keyboard_excludes_the_media_service() {
        assert!(primary_keyboard(Some(1), Some(6)));
        assert!(!primary_keyboard(Some(12), Some(1)));
        assert!(!primary_keyboard(None, Some(6)));
    }

    #[test]
    fn physical_slots_survive_reconnection_but_unidentified_services_do_not() {
        let id = |port, reg| identifier(false, Some(1278), Some(33), Some(port), None, reg);
        assert_eq!(id(0x120000, 10), "hid:04fe:0021:00120000");
        assert_eq!(id(1, 10), id(1, 11));
        assert_ne!(id(1, 10), id(2, 10));
        assert_ne!(id(0, 10), id(0, 11));
        let serial = |n| identifier(false, Some(1), Some(2), None, Some(n), 10);
        assert_ne!(serial("first"), serial("second"));
        assert!(!serial("first").contains("first"));
        assert_eq!(serial(" "), "session:a");
        assert_eq!(serial("00:00:00"), "session:a");
        assert_eq!(serial("Unknown"), "session:a");
        assert_eq!(label("ABC\t Keyboard\n\u{1b}"), "ABC Keyboard");
    }
}
