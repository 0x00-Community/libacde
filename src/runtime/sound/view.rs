use pipewire::spa;
use pipewire::spa::param::ParamType;
use pipewire::spa::pod::Value as PodValue;
use serde_json::{Value, json};

use super::{DeviceObj, MAX_VOLUME, Model, NodeObj, SINK, SOURCE, Vol, field, info_of, int, ints, text};

impl Model {
    fn ports(&self, node: &NodeObj, output: bool) -> (Vec<Value>, Option<String>, Option<String>) {
        let Some((device, profile_device)) = self.target(node) else { return (Vec::new(), None, None) };
        let direction = i64::from(if output { spa::sys::SPA_DIRECTION_OUTPUT } else { spa::sys::SPA_DIRECTION_INPUT });
        let profile = Self::active_profile(device);
        let mut ports: Vec<(i64, Value)> = device
            .params
            .get(&ParamType::EnumRoute.as_raw())
            .into_iter()
            .flatten()
            .filter(|r| int(field(r, spa::sys::SPA_PARAM_ROUTE_direction)) == Some(direction))
            .filter(|r| ints(field(r, spa::sys::SPA_PARAM_ROUTE_devices)).contains(&profile_device))
            .filter(|r| {
                profile.is_none_or(|p| {
                    let profiles = ints(field(r, spa::sys::SPA_PARAM_ROUTE_profiles));
                    profiles.is_empty() || profiles.contains(&p)
                })
            })
            .filter_map(|r| {
                let index = int(field(r, spa::sys::SPA_PARAM_ROUTE_index))?;
                let priority = int(field(r, spa::sys::SPA_PARAM_ROUTE_priority)).unwrap_or(0);
                let name = text(field(r, spa::sys::SPA_PARAM_ROUTE_name)).unwrap_or_default();
                let label = text(field(r, spa::sys::SPA_PARAM_ROUTE_description)).filter(|d| !d.is_empty()).unwrap_or(name);
                Some((priority, json!({ "id": index.to_string(), "name": label, "available": available(field(r, spa::sys::SPA_PARAM_ROUTE_available)) })))
            })
            .collect();
        ports.sort_by_key(|p| std::cmp::Reverse(p.0));
        let active = self.route(device, profile_device);
        let kind = active.and_then(|r| {
            let info = info_of(r, spa::sys::SPA_PARAM_ROUTE_info);
            let name = text(field(r, spa::sys::SPA_PARAM_ROUTE_name)).unwrap_or_default().to_owned();
            port_kind(info.get("port.type").map(String::as_str).unwrap_or_default(), &name)
        });
        let active = active.and_then(|r| int(field(r, spa::sys::SPA_PARAM_ROUTE_index))).map(|i| i.to_string());
        (ports.into_iter().map(|(_, p)| p).collect(), active, kind)
    }

    fn device_json(&self, id: u32, node: &NodeObj, output: bool) -> Value {
        let default = self.defaults.get(if output { SINK } else { SOURCE });
        let name = node.global.get("node.name").or_else(|| node.info.get("node.name"));
        let vol = self.volume_of(node);
        let (ports, active, kind) = self.ports(node, output);
        let card = self.target(node).map(|_| node.info.get("device.id").cloned().unwrap_or_default());
        let bus = self.target(node).and_then(|(d, _)| d.info.get("device.bus").cloned()).unwrap_or_default();
        let port = match bus.as_str() {
            "bluetooth" => "bluetooth".to_owned(),
            _ => kind.unwrap_or_else(|| {
                if bus == "usb" {
                    "usb".to_owned()
                } else if output {
                    "speaker".to_owned()
                } else {
                    "mic".to_owned()
                }
            }),
        };
        json!({
            "id": id.to_string(),
            "name": Self::name_of(node, &["node.description", "node.nick", "node.name"]),
            "port": port,
            "isDefault": default.is_some() && default == name,
            "volume": vol.as_ref().map(Vol::volume).unwrap_or(0.0),
            "muted": vol.as_ref().is_some_and(|v| v.mute),
            "balance": vol.as_ref().and_then(Vol::balance),
            "ports": ports,
            "activePort": active,
            "card": card,
            "virtual": card.is_none(),
        })
    }

    fn stream_json(&self, id: u32, node: &NodeObj, playback: bool) -> Value {
        let vol = self.volume_of(node);
        let device = self.links.values().find_map(|(out, input)| {
            let other = if playback && *out == id {
                *input
            } else if !playback && *input == id {
                *out
            } else {
                return None;
            };
            self.nodes.get(&other).filter(|n| Self::class(n).starts_with("Audio/")).map(|_| other.to_string())
        });
        json!({
            "id": id.to_string(),
            "kind": if playback { "playback" } else { "capture" },
            "app": Self::name_of(node, &["application.name", "node.description", "application.process.binary", "node.name"]),
            "appId": Self::name_of(node, &["application.id"]),
            "title": Self::name_of(node, &["media.name"]),
            "icon": Self::name_of(node, &["application.icon-name", "media.icon-name"]),
            "volume": vol.as_ref().map(Vol::volume).unwrap_or(0.0),
            "muted": vol.as_ref().is_some_and(|v| v.mute),
            "balance": vol.as_ref().and_then(Vol::balance),
            "device": device,
        })
    }

    fn card_json(id: u32, device: &DeviceObj) -> Value {
        let active = Self::active_profile(device);
        let mut profiles: Vec<(i64, bool, Value)> = device
            .params
            .get(&ParamType::EnumProfile.as_raw())
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let name = text(field(p, spa::sys::SPA_PARAM_PROFILE_name))?.to_owned();
                let label = text(field(p, spa::sys::SPA_PARAM_PROFILE_description)).filter(|d| !d.is_empty()).unwrap_or(&name).to_owned();
                let priority = int(field(p, spa::sys::SPA_PARAM_PROFILE_priority)).unwrap_or(0);
                let available = available(field(p, spa::sys::SPA_PARAM_PROFILE_available));
                let index = int(field(p, spa::sys::SPA_PARAM_PROFILE_index));
                let off = name == "off";
                Some((priority, off, json!({ "id": name, "name": label, "available": available, "active": index.is_some() && index == active })))
            })
            .collect();
        profiles.sort_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)));
        let profile = profiles.iter().find(|(_, _, p)| p["active"] == true).map(|(_, _, p)| p["id"].clone()).unwrap_or(Value::Null);
        let label = ["device.description", "device.nick", "device.name"]
            .iter()
            .find_map(|k| device.info.get(*k).filter(|v| !v.is_empty()))
            .cloned()
            .unwrap_or_default();
        json!({
            "id": id.to_string(),
            "name": label,
            "icon": device.info.get("device.icon-name").cloned().unwrap_or_default(),
            "bus": device.info.get("device.bus").cloned().unwrap_or_default(),
            "profile": profile,
            "profiles": profiles.into_iter().map(|(_, _, mut p)| {
                if let Some(o) = p.as_object_mut() {
                    o.remove("active");
                }
                p
            }).collect::<Vec<_>>(),
        })
    }
}

fn available(value: Option<&PodValue>) -> Value {
    match int(value).map(|v| v as u32) {
        Some(spa::sys::SPA_PARAM_AVAILABILITY_yes) => Value::Bool(true),
        Some(spa::sys::SPA_PARAM_AVAILABILITY_no) => Value::Bool(false),
        _ => Value::Null,
    }
}

fn port_kind(port_type: &str, name: &str) -> Option<String> {
    let name = name.to_ascii_lowercase();
    let kind = match port_type {
        "headphones" | "headset" | "handset" => "headphones",
        "hdmi" | "displayport" => "hdmi",
        "speaker" => "speaker",
        "mic" => "mic",
        "usb" => "usb",
        "bluetooth" => "bluetooth",
        _ if name.contains("headphone") || name.contains("headset") => "headphones",
        _ if name.contains("hdmi") || name.contains("iec958") => "hdmi",
        _ if name.contains("speaker") => "speaker",
        _ if name.contains("mic") => "mic",
        _ => return None,
    };
    Some(kind.to_owned())
}

pub(super) fn snapshot(m: &Model) -> Value {
    let mut ids: Vec<&u32> = m.nodes.keys().collect();
    ids.sort();
    let (mut outputs, mut inputs, mut streams) = (Vec::new(), Vec::new(), Vec::new());
    for id in ids {
        let node = &m.nodes[id];
        let class = Model::class(node);
        if class.starts_with("Audio/Sink") {
            outputs.push(m.device_json(*id, node, true));
        } else if class.starts_with("Audio/Source") {
            inputs.push(m.device_json(*id, node, false));
        } else if node.info.get("stream.monitor").is_none_or(|v| v != "true") {
            streams.push(m.stream_json(*id, node, class == "Stream/Output/Audio"));
        }
    }
    let mut cards: Vec<(&u32, &DeviceObj)> = m.devices.iter().collect();
    cards.sort_by_key(|(id, _)| **id);
    json!({
        "outputs": outputs,
        "inputs": inputs,
        "streams": streams,
        "cards": cards.into_iter().map(|(id, d)| Model::card_json(*id, d)).collect::<Vec<_>>(),
        "maxVolume": MAX_VOLUME,
    })
}
