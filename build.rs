//! Puts the icon and version details into the Windows program file.

fn main() {
    println!("cargo::rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/icon.ico")
            .set("ProductName", "QuickConvert")
            // This is the name in the Task Manager.
            .set("FileDescription", "QuickConvert");
        if let Err(error) = resource.compile() {
            // The app works without an icon, so do not stop the build.
            println!("cargo::warning=no program icon: {error}");
        }
    }
}
