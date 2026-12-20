fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/panel.slint", config).expect("compile ui/panel.slint");
    // Common Controls v6 is needed for the update dialog (TaskDialog). DPI awareness is set in code.
    winresource::WindowsResource::new()
        .set_icon("assets/duskshift.ico")
        .set_manifest(MANIFEST)
        .compile()
        .expect("embed icon and manifest");
}

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<dependency><dependentAssembly>
<assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
</dependentAssembly></dependency>
</assembly>"#;
