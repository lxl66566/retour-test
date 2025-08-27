use std::{path::Path, time::Duration};

use dll_syringe::{process::OwnedProcess, Syringe};

fn main() {
    // find target process by name
    let target_process = OwnedProcess::find_first_by_name("python").unwrap();

    // create a new syringe for the target process
    let syringe = Syringe::for_process(target_process);

    // inject the payload into the target process
    let dll = if Path::new("target/release/speedhacklib.dll").exists() {
        Path::new("target/release/speedhacklib.dll")
    } else if Path::new("target/debug/speedhacklib.dll").exists() {
        Path::new("target/debug/speedhacklib.dll")
    } else {
        panic!("please build the speedhacklib first");
    };
    let injected_payload = syringe.inject(dll).unwrap();

    // do something else
    std::thread::sleep(Duration::from_secs(100000));

    // eject the payload from the target (optional)
    syringe.eject(injected_payload).unwrap();
}
