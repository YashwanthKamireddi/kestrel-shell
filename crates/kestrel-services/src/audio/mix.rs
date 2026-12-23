//! The computer's sound and the microphone together, for a screen recording (wf-recorder takes
//! one sound source): a virtual source made for the recording, the default output's monitor
//! and the default microphone linked into it, as a PipeWire graph does it (`pw-cli create-node
//! adapter factory.name=support.null-audio-sink media.class=Audio/Source/Virtual`, then
//! `pw-link`), made over kestrel's own connection: no module, no helper program. It goes when
//! the recording ends (`Command::EndMix`) or with kestrel's connection.

use super::Reply;
use pipewire as pw;
use pw::properties::PropertiesBox;
use std::collections::HashMap;

/// The source's name (what the recorder is given).
pub const NAME: &str = "kestrel-recording";

/// A port of the graph: its node, its name ("monitor_FL", "capture_MONO", "input_FR") and
/// whether sound comes out of it.
pub(super) struct Port {
    pub node: u32,
    pub name: String,
    pub out: bool,
}

/// The source being made or made: its proxy (kept, or the object goes), its links, and who
/// waits for its name.
pub(super) struct Mix {
    _node: pw::node::Node,
    links: Vec<pw::link::Link>,
    reply: Option<Reply<Result<String, String>>>,
}

/// Makes the source; linked once its ports are there (`wire`).
pub(super) fn make(
    core: &pw::core::CoreRc,
    reply: Reply<Result<String, String>>,
) -> Result<Mix, String> {
    let mut p = PropertiesBox::new();
    for (k, v) in [
        ("factory.name", "support.null-audio-sink"),
        ("node.name", NAME),
        ("node.description", "kestrel recording"),
        ("media.class", "Audio/Source/Virtual"),
        ("audio.position", "[ FL FR ]"),
        ("node.virtual", "true"),
        // Never anyone's default microphone.
        ("priority.session", "0"),
        ("priority.driver", "0"),
    ] {
        p.insert(k, v);
    }
    let node = core
        .create_object::<pw::node::Node>("adapter", &p)
        .map_err(|e| format!("the recording's sound source: {e}"))?;
    Ok(Mix {
        _node: node,
        links: Vec::new(),
        reply: Some(reply),
    })
}

/// The channel a port carries ("FL" of "monitor_FL"), and which of the source's inputs it
/// goes to: a mono microphone to both.
fn targets(name: &str) -> &'static [&'static str] {
    match name.rsplit('_').next().unwrap_or("") {
        "FL" => &["FL"],
        "FR" => &["FR"],
        _ => &["FL", "FR"],
    }
}

impl Mix {
    pub fn waiting(&self) -> bool {
        self.reply.is_some()
    }

    /// Links the output's monitor and the microphone into the source once its inputs are
    /// there (`node`: its id; `sink`, `source`: the defaults' ids), then says its name. Nothing
    /// while the source's inputs are not all there yet.
    pub(super) fn wire(
        &mut self,
        core: &pw::core::CoreRc,
        ports: &HashMap<u32, Port>,
        node: u32,
        sink: Option<u32>,
        source: Option<u32>,
    ) {
        if self.reply.is_none() {
            return;
        }
        let inputs: HashMap<&str, u32> = ports
            .iter()
            .filter(|(_, p)| p.node == node && !p.out)
            .filter_map(|(id, p)| Some((p.name.rsplit('_').next()?, *id)))
            .collect();
        if !(inputs.contains_key("FL") && inputs.contains_key("FR")) {
            return;
        }
        let from = |n: Option<u32>, monitor: bool| -> Vec<(u32, &str)> {
            ports
                .iter()
                .filter(|(_, p)| {
                    Some(p.node) == n && p.out && p.name.starts_with("monitor_") == monitor
                })
                .map(|(id, p)| (*id, p.name.as_str()))
                .collect()
        };
        let mut made = 0;
        for (port, name) in from(sink, true).into_iter().chain(from(source, false)) {
            for ch in targets(name) {
                let Some(&to) = inputs.get(ch) else {
                    continue;
                };
                let mut p = PropertiesBox::new();
                p.insert("link.output.port", port.to_string());
                p.insert("link.input.port", to.to_string());
                match core.create_object::<pw::link::Link>("link-factory", &p) {
                    Ok(l) => {
                        self.links.push(l);
                        made += 1;
                    }
                    Err(e) => log::warn!("audio: recording link {name} → {ch}: {e}"),
                }
            }
        }
        log::info!("audio: recording source made, {made} links");
        if let Some(r) = self.reply.take() {
            r.send(if made > 0 {
                Ok(NAME.to_string())
            } else {
                Err("nothing to record from".into())
            });
        }
    }
}
