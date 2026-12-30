//! Access the individual HID services, never the global event system property.
use super::keyboard::{MODIFIERS, identifier, label, live_map, primary_keyboard};
use super::{Device, Layer, Service, keymap::KeyMap, saved};
use objc2_core_foundation::{CFBoolean, CFNumber, CFRetained, CFString, CFType};
use objc2_io_kit::{IOHIDEventSystemClient, IOHIDServiceClient};
use std::io;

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

impl Hid {
    fn preference(&self) -> io::Result<&str> {
        self.preference
            .as_deref()
            .ok_or_else(|| io::Error::other(super::MISSING_KEY))
    }

    fn map(&self, key: &str) -> io::Result<Option<KeyMap>> {
        self.service
            .property(&CFString::from_str(key))
            .as_deref()
            .map(KeyMap::parse)
            .transpose()
            .map_err(|e| io::Error::new(e.kind(), format!("{key}: {e}")))
    }
}

impl Service for Hid {
    fn preference_key(&self) -> Option<&str> {
        self.preference.as_deref()
    }

    fn sync_preferences(&self) -> io::Result<()> {
        saved::sync()
    }

    fn read(&self, layer: Layer) -> io::Result<Option<KeyMap>> {
        if layer == Layer::Saved {
            return saved::read_cached(self.preference()?);
        }
        let modifiers = live_map(self.map(MODIFIERS)?, self.map(USER_MAP)?)?;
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
