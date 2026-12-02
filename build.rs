fn main() {
    // Bibliothèque Slint partagée (`@opela`), publiée par libs/build.rs.
    let opela_ui = std::env::var("DEP_OPELA_UI").expect("DEP_OPELA_UI : dépendance sur le crate opela");
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        .with_library_paths([("opela".to_owned(), opela_ui.into())].into());
    slint_build::compile_with_config("ui/main.slint", config).expect("compilation des fichiers Slint");
}
