//! The measured subjects: our asynchronous reader and writer and each
//! competitor's equivalent operation.

use rdf_jsonld_codec::InputForm;
use tokio::runtime::Runtime;

use crate::{corpus::Workload, read, sink::Counter, write::Quads};

/// One measured implementation of one direction.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    NativeRead,
    NativeLentRead,
    OxjsonldRead,
    JsonLdRead,
    SophiaRead,
    OxixmlRead,
    JsonldRead,
    NativeWrite,
    OxjsonldWrite,
    SophiaWrite,
    OxixmlWrite,
}

impl Subject {
    /// The readers with a streaming mode. oxixml-jsonld has a streaming profile
    /// too, but it only checks the order: the whole document is held either way.
    const STREAMING: [Self; 3] = [Self::NativeRead, Self::NativeLentRead, Self::OxjsonldRead];
    /// The readers in their general mode, the only one that some have.
    const GENERAL: [Self; 7] = [
        Self::NativeRead,
        Self::NativeLentRead,
        Self::OxjsonldRead,
        Self::JsonLdRead,
        Self::SophiaRead,
        Self::OxixmlRead,
        Self::JsonldRead,
    ];
    pub const WRITERS: [Self; 4] = [
        Self::NativeWrite,
        Self::OxjsonldWrite,
        Self::SophiaWrite,
        Self::OxixmlWrite,
    ];

    /// The subject chosen through `BENCH_SUBJECT`: its index in the readers of
    /// the general mode, then writers.
    pub fn from_env() -> Option<Self> {
        let index: usize = std::env::var("BENCH_SUBJECT").ok()?.parse().ok()?;
        Self::GENERAL
            .iter()
            .chain(&Self::WRITERS)
            .nth(index)
            .copied()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::NativeRead | Self::NativeWrite => "rdf-jsonld-codec",
            Self::NativeLentRead => "rdf-jsonld-codec, lent",
            Self::OxjsonldRead | Self::OxjsonldWrite => "oxjsonld",
            Self::JsonLdRead => "json-ld",
            Self::SophiaRead | Self::SophiaWrite => "sophia_jsonld",
            Self::OxixmlRead | Self::OxixmlWrite => "oxixml-jsonld",
            Self::JsonldRead => "jsonld",
        }
    }

    /// Who it is for `scripts/competitor_watch.py`. Lent quads are not compared:
    /// no competitor lends.
    pub fn side(self) -> &'static str {
        match self {
            Self::NativeRead | Self::NativeWrite => "ours",
            Self::NativeLentRead => "ours-lent",
            _ => "competitor",
        }
    }

    /// The readers that can be told to expect `form`.
    pub fn readers(form: InputForm) -> &'static [Self] {
        match form {
            InputForm::Streaming => &Self::STREAMING,
            InputForm::General => &Self::GENERAL,
        }
    }

    /// Read `workload`, returning the quad count.
    pub fn read(self, runtime: &Runtime, workload: &Workload) -> usize {
        match self {
            Self::NativeRead => read::native(runtime, workload),
            Self::NativeLentRead => read::native_lent(runtime, workload),
            Self::OxjsonldRead => read::oxjsonld(runtime, workload),
            Self::JsonLdRead => read::json_ld(workload),
            Self::SophiaRead => read::sophia(runtime, workload),
            Self::OxixmlRead => read::oxixml(runtime, workload),
            Self::JsonldRead => read::jsonld(runtime, workload),
            _ => unreachable!("not a reader"),
        }
    }

    /// Write `quads` to a counting sink, returning the bytes written.
    pub fn write(self, runtime: &Runtime, quads: &Quads) -> usize {
        match self {
            Self::NativeWrite => quads.native(runtime, Counter::default()).bytes,
            Self::OxjsonldWrite => quads.oxjsonld(runtime, Counter::default()).bytes,
            Self::OxixmlWrite => quads.oxixml(runtime, Counter::default()).bytes,
            Self::SophiaWrite => {
                let mut sink = Counter::default();
                quads.sophia(&mut sink);
                sink.bytes
            }
            _ => unreachable!("not a writer"),
        }
    }

    /// Write `quads` into memory and read the output back with oxjsonld, so
    /// every writer is checked to produce the same number of quads.
    pub fn written_quads(self, runtime: &Runtime, quads: &Quads) -> usize {
        let bytes = match self {
            Self::NativeWrite => quads.native(runtime, Vec::new()),
            Self::OxjsonldWrite => quads.oxjsonld(runtime, Vec::new()),
            Self::OxixmlWrite => quads.oxixml(runtime, Vec::new()),
            Self::SophiaWrite => {
                let mut sink = Vec::new();
                quads.sophia(&mut sink);
                sink
            }
            _ => unreachable!("not a writer"),
        };
        let mut count = 0;
        for quad in oxjsonld::JsonLdParser::new().for_slice(&bytes) {
            quad.unwrap();
            count += 1;
        }
        count
    }
}
