//! RDF to JSON-LD (fromRdf): every writer serializes the same quads, decoded
//! once into its own term model outside the measurement.

use rdf_jsonld_codec::{JsonLdReader, JsonLdWriter, ReadOptions, WriteOptions};
use rdf_structural_model::Quad;
use sophia_api::{
    quad::{Quad as _, Spog},
    serializer::QuadSerializer,
    source::QuadSource,
    term::{SimpleTerm, Term as _},
};
use tokio::{io::AsyncWrite, runtime::Runtime};

use crate::{corpus::Workload, read::scope};

type SophiaQuad = Spog<SimpleTerm<'static>>;

/// The workload's quads in each engine's own term model.
pub struct Quads {
    native: Vec<Quad>,
    oxjsonld: Vec<oxrdf::Quad>,
    oxixml: Vec<oxixml_model::Quad>,
    sophia: Vec<SophiaQuad>,
}

impl Quads {
    pub fn decode(runtime: &Runtime, workload: &Workload) -> Self {
        let (native, oxjsonld, oxixml) = runtime.block_on(async {
            let mut options = ReadOptions::new(scope());
            options.form = workload.form;
            let mut reader = JsonLdReader::new(workload.bytes.as_slice(), options).unwrap();
            let mut native = Vec::new();
            while let Some(quad) = reader.next_quad().await.unwrap() {
                native.push(quad);
            }
            let mut parser =
                oxjsonld::JsonLdParser::new().for_tokio_async_reader(workload.bytes.as_slice());
            let mut oxjsonld = Vec::new();
            while let Some(quad) = parser.next().await {
                oxjsonld.push(quad.unwrap());
            }
            let mut parser = oxixml_jsonld::JsonLdParser::new()
                .for_tokio_async_reader(workload.bytes.as_slice());
            let mut oxixml = Vec::new();
            while let Some(quad) = parser.next().await {
                oxixml.push(quad.unwrap());
            }
            (native, oxjsonld, oxixml)
        });
        let mut sophia = Vec::new();
        runtime
            .block_on(sophia_jsonld::JsonLdParser::new().async_parse_str(workload.text()))
            .for_each_quad(|quad| {
                let ([s, p, o], g) = quad.spog();
                sophia.push((
                    [s.into_term(), p.into_term(), o.into_term()],
                    g.map(|graph| graph.into_term()),
                ));
            })
            .unwrap();
        assert_eq!(
            native.len(),
            oxjsonld.len(),
            "decoders disagree on quad count"
        );
        assert_eq!(
            native.len(),
            sophia.len(),
            "decoders disagree on quad count"
        );
        assert_eq!(
            native.len(),
            oxixml.len(),
            "decoders disagree on quad count"
        );
        Self {
            native,
            oxjsonld,
            oxixml,
            sophia,
        }
    }

    pub fn len(&self) -> usize {
        self.native.len()
    }

    /// The native asynchronous writer into `sink`.
    pub fn native<W: AsyncWrite + Unpin>(&self, runtime: &Runtime, sink: W) -> W {
        runtime.block_on(async {
            let options = WriteOptions {
                scope: scope(),
                max_item_bytes: 1 << 24,
                use_rdf_type: false,
                use_native_types: false,
                rdf_direction: None,
            };
            let mut writer = JsonLdWriter::new(sink, options);
            for quad in &self.native {
                writer.write_quad(quad).await.unwrap();
            }
            writer.finish().await.unwrap()
        })
    }

    /// oxjsonld's tokio serializer into `sink`.
    pub fn oxjsonld<W: AsyncWrite + Unpin>(&self, runtime: &Runtime, sink: W) -> W {
        runtime.block_on(async {
            let mut serializer = oxjsonld::JsonLdSerializer::new().for_tokio_async_writer(sink);
            for quad in &self.oxjsonld {
                serializer.serialize_quad(quad).await.unwrap();
            }
            serializer.finish().await.unwrap()
        })
    }

    /// oxixml-jsonld's tokio serializer into `sink`.
    pub fn oxixml<W: AsyncWrite + Unpin>(&self, runtime: &Runtime, sink: W) -> W {
        runtime.block_on(async {
            let mut serializer =
                oxixml_jsonld::JsonLdSerializer::new().for_tokio_async_writer(sink);
            for quad in &self.oxixml {
                serializer.serialize_quad(quad).await.unwrap();
            }
            serializer.finish().await.unwrap()
        })
    }

    /// sophia_jsonld's serializer (fromRdf in memory, then print) into `sink`.
    pub fn sophia<W: std::io::Write>(&self, sink: &mut W) {
        sophia_jsonld::JsonLdSerializer::new(sink)
            .serialize_dataset(&self.sophia)
            .unwrap();
    }
}
