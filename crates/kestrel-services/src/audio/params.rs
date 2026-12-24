//! The PipeWire params the sound service reads and writes, as plain values: a node's or a
//! route's `Props` (volumes, mute, channel map), a card's routes (`Route`) and profiles
//! (`EnumProfile`, `Profile`). Read field by field from the raw pod (unknown fields skipped,
//! as pipewire-pulse's `spa_pod_parse_object` does), written as pipewire-pulse writes them
//! (module-protocol-pulse/pulse-server.c: `set_node_volume_mute`, `set_card_volume_mute_delay`,
//! `set_card_profile`).

use pipewire::spa::pod::deserialize::PodDeserializer;
use pipewire::spa::pod::serialize::PodSerializer;
use pipewire::spa::pod::{Object, Pod, Property, Value, ValueArray};
use pipewire::spa::sys as spa;

/// What a `Props` object says about volume (each field only when it is there).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Volume {
    /// Linear gain per channel.
    pub(super) volumes: Option<Vec<f32>>,
    pub(super) mute: Option<bool>,
    /// Channel positions (`SPA_AUDIO_CHANNEL_*`).
    pub(super) map: Option<Vec<u32>>,
}

impl Volume {
    /// Fields this one lacks, taken from `other`.
    pub(super) fn or(mut self, other: &Volume) -> Volume {
        if self.volumes.is_none() {
            self.volumes.clone_from(&other.volumes);
        }
        if self.mute.is_none() {
            self.mute = other.mute;
        }
        if self.map.is_none() {
            self.map.clone_from(&other.map);
        }
        self
    }
}

/// A card's active route (its port in use for one of its devices).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Route {
    pub(super) index: i32,
    /// The card's device it serves (a node's `card.profile.device`).
    pub(super) device: i32,
    pub(super) name: String,
    /// `SPA_PARAM_AVAILABILITY_*`.
    pub(super) available: u32,
    pub(super) props: Volume,
}

/// One of a card's ports (an `EnumRoute` entry): what pulse calls a port, listed for every
/// device and profile it serves.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Port {
    pub(super) index: i32,
    /// `SPA_DIRECTION_*` of the sound's flow: an output's ports are `OUTPUT`.
    pub(super) direction: u32,
    pub(super) name: String,
    /// What it is called to a person ("Speaker", "Headphones").
    pub(super) description: String,
    /// The card's ranking of it (higher first).
    pub(super) priority: u32,
    /// `SPA_PARAM_AVAILABILITY_*`.
    pub(super) available: u32,
    /// The card's devices it serves (nodes' `card.profile.device`).
    pub(super) devices: Vec<i32>,
    /// The profiles it is offered in.
    pub(super) profiles: Vec<i32>,
}

/// One of a card's profiles.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Profile {
    pub(super) index: i32,
    pub(super) name: String,
    pub(super) description: String,
    /// The card's ranking of it (higher first).
    pub(super) priority: u32,
    /// `SPA_PARAM_AVAILABILITY_*`.
    pub(super) available: u32,
}

fn string(p: &Pod) -> Option<String> {
    p.get_string_raw()
        .ok()
        .flatten()
        .map(|s| s.to_string_lossy().into_owned())
}

fn array(p: &Pod) -> Option<ValueArray> {
    // `as_bytes` ends at the body, without the padding to 8 bytes that every pod has, and the
    // deserializer reads that padding: an array of one 4-byte value (a mono stream's volume, a
    // port's one device) was refused, so given back padded.
    let mut b = p.as_bytes().to_vec();
    b.resize(b.len().next_multiple_of(8), 0);
    match PodDeserializer::deserialize_any_from(&b) {
        Ok((_, Value::ValueArray(a))) => Some(a),
        _ => None,
    }
}

/// A `Props` object's volume fields.
pub(super) fn volume(pod: &Pod) -> Volume {
    let mut v = Volume::default();
    let Ok(obj) = pod.as_object() else {
        return v;
    };
    for p in obj.props() {
        match p.key().0 {
            spa::SPA_PROP_channelVolumes => {
                if let Some(ValueArray::Float(f)) = array(p.value()) {
                    v.volumes = Some(f);
                }
            }
            spa::SPA_PROP_mute => v.mute = p.value().get_bool().ok(),
            spa::SPA_PROP_channelMap => {
                if let Some(ValueArray::Id(ids)) = array(p.value()) {
                    v.map = Some(ids.into_iter().map(|i| i.0).collect());
                }
            }
            _ => {}
        }
    }
    v
}

/// A `Route` object.
pub(super) fn route(pod: &Pod) -> Option<Route> {
    let obj = pod.as_object().ok()?;
    let mut r = Route {
        index: -1,
        device: -1,
        ..Route::default()
    };
    for p in obj.props() {
        let v = p.value();
        match p.key().0 {
            spa::SPA_PARAM_ROUTE_index => r.index = v.get_int().ok()?,
            spa::SPA_PARAM_ROUTE_device => r.device = v.get_int().ok()?,
            spa::SPA_PARAM_ROUTE_name => r.name = string(v).unwrap_or_default(),
            spa::SPA_PARAM_ROUTE_available => r.available = v.get_id().map(|i| i.0).unwrap_or(0),
            spa::SPA_PARAM_ROUTE_props => r.props = volume(v),
            _ => {}
        }
    }
    (r.index >= 0 && r.device >= 0).then_some(r)
}

fn ints(p: &Pod) -> Vec<i32> {
    match array(p) {
        Some(ValueArray::Int(v)) => v,
        _ => Vec::new(),
    }
}

/// An `EnumRoute` entry.
pub(super) fn port(pod: &Pod) -> Option<Port> {
    let obj = pod.as_object().ok()?;
    let mut r = Port {
        index: -1,
        ..Port::default()
    };
    for p in obj.props() {
        let v = p.value();
        match p.key().0 {
            spa::SPA_PARAM_ROUTE_index => r.index = v.get_int().ok()?,
            spa::SPA_PARAM_ROUTE_direction => r.direction = v.get_id().ok()?.0,
            spa::SPA_PARAM_ROUTE_name => r.name = string(v)?,
            spa::SPA_PARAM_ROUTE_description => r.description = string(v).unwrap_or_default(),
            spa::SPA_PARAM_ROUTE_priority => {
                r.priority = v
                    .get_int()
                    .ok()
                    .and_then(|p| u32::try_from(p).ok())
                    .unwrap_or(0);
            }
            spa::SPA_PARAM_ROUTE_available => r.available = v.get_id().map(|i| i.0).unwrap_or(0),
            spa::SPA_PARAM_ROUTE_devices => r.devices = ints(v),
            spa::SPA_PARAM_ROUTE_profiles => r.profiles = ints(v),
            _ => {}
        }
    }
    (r.index >= 0).then_some(r)
}

/// An `EnumProfile` entry.
pub(super) fn profile(pod: &Pod) -> Option<Profile> {
    let obj = pod.as_object().ok()?;
    let mut f = Profile {
        index: -1,
        ..Profile::default()
    };
    for p in obj.props() {
        let v = p.value();
        match p.key().0 {
            spa::SPA_PARAM_PROFILE_index => f.index = v.get_int().ok()?,
            spa::SPA_PARAM_PROFILE_name => f.name = string(v)?,
            spa::SPA_PARAM_PROFILE_description => f.description = string(v).unwrap_or_default(),
            spa::SPA_PARAM_PROFILE_priority => {
                f.priority = v
                    .get_int()
                    .ok()
                    .and_then(|p| u32::try_from(p).ok())
                    .unwrap_or(0);
            }
            spa::SPA_PARAM_PROFILE_available => {
                f.available = v.get_id().map(|i| i.0).unwrap_or(0);
            }
            _ => {}
        }
    }
    if f.description.is_empty() {
        f.description.clone_from(&f.name);
    }
    (f.index >= 0).then_some(f)
}

/// The active `Profile`'s index.
pub(super) fn active_profile(pod: &Pod) -> Option<i32> {
    pod.as_object()
        .ok()?
        .find_prop(pipewire::spa::utils::Id(spa::SPA_PARAM_PROFILE_index))?
        .value()
        .get_int()
        .ok()
}

fn bytes(obj: Object) -> Option<Vec<u8>> {
    PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(obj))
        .ok()
        .map(|(c, _)| c.into_inner())
}

fn props_object(volumes: Option<&[f32]>, mute: Option<bool>) -> Object {
    let mut properties = Vec::new();
    if let Some(v) = volumes {
        properties.push(Property::new(
            spa::SPA_PROP_channelVolumes,
            Value::ValueArray(ValueArray::Float(v.to_vec())),
        ));
    }
    if let Some(m) = mute {
        properties.push(Property::new(spa::SPA_PROP_mute, Value::Bool(m)));
    }
    Object {
        type_: spa::SPA_TYPE_OBJECT_Props,
        id: spa::SPA_PARAM_Props,
        properties,
    }
}

/// A node's `Props` with these volumes and/or mute.
pub(super) fn props_pod(volumes: Option<&[f32]>, mute: Option<bool>) -> Option<Vec<u8>> {
    bytes(props_object(volumes, mute))
}

/// A card's `Route` setting its port's volumes and/or mute, kept across restarts (`save`).
pub(super) fn route_pod(
    index: i32,
    device: i32,
    volumes: Option<&[f32]>,
    mute: Option<bool>,
) -> Option<Vec<u8>> {
    bytes(Object {
        type_: spa::SPA_TYPE_OBJECT_ParamRoute,
        id: spa::SPA_PARAM_Route,
        properties: vec![
            Property::new(spa::SPA_PARAM_ROUTE_index, Value::Int(index)),
            Property::new(spa::SPA_PARAM_ROUTE_device, Value::Int(device)),
            Property::new(
                spa::SPA_PARAM_ROUTE_props,
                Value::Object(props_object(volumes, mute)),
            ),
            Property::new(spa::SPA_PARAM_ROUTE_save, Value::Bool(true)),
        ],
    })
}

/// A card's `Profile` switched to `index`, kept across restarts (`save`).
pub(super) fn profile_pod(index: i32) -> Option<Vec<u8>> {
    bytes(Object {
        type_: spa::SPA_TYPE_OBJECT_ParamProfile,
        id: spa::SPA_PARAM_Profile,
        properties: vec![
            Property::new(spa::SPA_PARAM_PROFILE_index, Value::Int(index)),
            Property::new(spa::SPA_PARAM_PROFILE_save, Value::Bool(true)),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_read_back() {
        let b = props_pod(Some(&[0.25, 0.5]), Some(true)).unwrap();
        let v = volume(Pod::from_bytes(&b).unwrap());
        assert_eq!(v.volumes, Some(vec![0.25, 0.5]));
        assert_eq!(v.mute, Some(true));
        assert_eq!(v.map, None);

        // One channel: an array whose body is not a multiple of 8 bytes.
        let b = props_pod(Some(&[0.75]), None).unwrap();
        let v = volume(Pod::from_bytes(&b).unwrap());
        assert_eq!(v.volumes, Some(vec![0.75]));

        let b = route_pod(3, 7, None, Some(false)).unwrap();
        let r = route(Pod::from_bytes(&b).unwrap()).unwrap();
        assert_eq!((r.index, r.device), (3, 7));
        assert_eq!(r.props.mute, Some(false));
        assert_eq!(r.props.volumes, None);

        let b = profile_pod(2).unwrap();
        assert_eq!(active_profile(Pod::from_bytes(&b).unwrap()), Some(2));
    }
}
