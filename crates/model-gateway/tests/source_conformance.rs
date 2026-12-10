use std::{
    fs,
    path::{Path, PathBuf},
};

use model_gateway::RoutingTable;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

#[test]
fn routing_models_do_not_leak_into_workspace_source() {
    let table = RoutingTable::load(workspace_root().join("config/routing.v2.toml"))
        .expect("routing table loads");
    let model_names: Vec<String> = table.model_identifiers().map(str::to_owned).collect();
    let root = workspace_root();
    let mut files = Vec::new();
    // `site/public/evidence` publishes verbatim evidence-chain envelopes
    // (hash-pinned, byte-exact); `site/out` is the generated static build
    // that embeds them. Both are evidence, not source. `docs/tickets` are
    // dated, operator-ratified work orders that legitimately name models
    // (MAMBO-8-03 carries the ratified route mapping in its own text), and
    // `products` are delivered trees whose docs record their verified live
    // integrations — none of them are factory source, where a routed model
    // name must never be a literal.
    let exempt = [
        root.join("config"),
        root.join("docs/tickets"),
        root.join("products"),
        root.join("site/public/evidence"),
        root.join("site/out"),
    ];
    collect_source_files(&root, &exempt, &mut files);

    let mut leaks = Vec::new();
    for file in files {
        let source = fs::read_to_string(&file).expect("read workspace source");
        for model in &model_names {
            if source.contains(model) {
                leaks.push(format!(
                    "{} contains routing model identifier",
                    file.display()
                ));
            }
        }
    }
    assert!(
        leaks.is_empty(),
        "model identifier leaks:\n{}",
        leaks.join("\n")
    );
}

fn collect_source_files(directory: &Path, exempt: &[PathBuf], files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("read source directory") {
        let path = entry.expect("directory entry").path();
        if path.is_dir() {
            // `reports` holds dated historical records that quote live
            // attribution evidence verbatim; like the evidence chain itself,
            // they legitimately name the models that served past runs.
            if exempt.contains(&path)
                || path.file_name().is_some_and(|name| {
                    matches!(
                        name.to_str(),
                        Some(".git" | ".tmp" | "fixtures" | "reports" | "research" | "target")
                    )
                })
            {
                continue;
            }
            collect_source_files(&path, exempt, files);
        } else if path.extension().is_some_and(|extension| {
            matches!(
                extension.to_str(),
                Some("json" | "md" | "rs" | "sql" | "toml" | "yaml" | "yml")
            )
        }) {
            files.push(path);
        }
    }
}
