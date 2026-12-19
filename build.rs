fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/panel.slint", config).expect("compile ui/panel.slint");
    winresource::WindowsResource::new().set_icon("assets/duskshift.ico").compile().expect("embed icon");
}
