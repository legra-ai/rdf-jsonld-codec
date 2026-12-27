//! How much work positions are, however many of them a caller asks for.

use iri_rfc3987::Iri;

use super::JsonLdReader;
use crate::reader::ReadOptions;

#[tokio::test]
async fn the_position_of_a_statement_costs_at_most_a_block() {
    const LONG: usize = 1 << 17;
    const BLOCK: u64 = 4096;
    for small in [
        r#",{"@id":"urn:s","urn:p":1}"#,
        ",{\"@context\":{\"@base\":\"urn:b\"},\n\"urn:p\":[1,2]}",
    ] {
        // The long string leaves the window large.
        let document = format!(
            r#"[{{"urn:p":"{}"}}{}]"#,
            "x".repeat(LONG),
            small.repeat(LONG / small.len())
        );
        let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
        let options = ReadOptions::new(scope);
        let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
        let mut statements = 0;
        while reader.next_quad().await.unwrap().is_some() {
            assert!(reader.position().byte_offset() > 0);
            statements += 1;
        }
        let work = reader.source.counting_work();
        let most = 4 * document.len() as u64 + statements * BLOCK;
        assert!(
            statements > 1_000 && work <= most,
            "{small}: {work} > {most}"
        );
    }
}
