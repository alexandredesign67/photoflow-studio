use pf_core::Catalog;
use pf_core::presets_io::{export_from_catalog, import_into_catalog};

const XMP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
 crs:Exposure2012="+0.30" crs:Contrast2012="+15" crs:Dehaze="+8">
<crs:Name><rdf:Alt><rdf:li xml:lang="x-default">Estádio</rdf:li></rdf:Alt></crs:Name>
</rdf:Description></rdf:RDF></x:xmpmeta>"#;

#[test]
fn import_and_export_presets() {
    let dir = tempfile::tempdir().unwrap();
    let cat = Catalog::open(&dir.path().join("cat.pfcat")).unwrap();
    let xmp = dir.path().join("estadio.xmp");
    std::fs::write(&xmp, XMP).unwrap();
    let bad = dir.path().join("quebrado.xmp");
    std::fs::write(&bad, "nada aqui").unwrap();

    // Importar duas vezes: o segundo ganha " (2)", nada é sobrescrito.
    let r = import_into_catalog(&cat, &[xmp.clone(), bad, xmp.clone()]).unwrap();
    assert!(r[0].ok && !r[1].ok && r[2].ok);
    assert_eq!(r[0].name, "Estádio");
    assert_eq!(r[2].name, "Estádio (2)");
    assert_eq!(r[0].ignored, vec!["Desembaçar".to_string()]);
    assert!(r[1].error.is_some());

    let list = cat.list_presets().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].params.exposure, 0.3);

    // Exportar como .pfpreset e importar de volta: ajustes idênticos.
    let out = dir.path().join("estadio.pfpreset");
    export_from_catalog(&cat, &list[0].id, &out).unwrap();
    let back = import_into_catalog(&cat, &[out]).unwrap();
    assert!(back[0].ok, "{:?}", back[0].error);
    assert_eq!(back[0].source, "PhotoFlow");
    let list = cat.list_presets().unwrap();
    let again = list.iter().find(|p| p.name == back[0].name).unwrap();
    assert_eq!(again.params, list[0].params);
    // O original importado (o .xmp) continua intacto.
    assert_eq!(std::fs::read_to_string(&xmp).unwrap(), XMP);
}
