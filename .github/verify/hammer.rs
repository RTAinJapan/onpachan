
#[cfg(test)]
mod hammer {
    use std::time::{Duration, Instant};

    #[test]
    fn hammer() {
        let devices = super::list_devices().unwrap();
        println!("devices {devices:?}");
        let phase = |name: &str, mut work: Box<dyn FnMut()>| {
            let (start, mut count) = (Instant::now(), 0);
            while start.elapsed() < Duration::from_secs(30) {
                work();
                count += 1;
            }
            println!("PHASE {name}: {count} times");
        };
        phase("list", Box::new(|| drop(super::list_devices().unwrap())));
        let (mut samples, mut failed) = (Vec::new(), false);
        phase(
            "open",
            Box::new(move || {
                for device in &devices {
                    samples.clear();
                    match super::Source::open(&device.id) {
                        Ok(mut source) => source.read(&mut samples).unwrap(),
                        Err(error) if !failed => {
                            failed = true;
                            println!("{}: {error:#}", device.name);
                        }
                        Err(_) => {}
                    }
                }
            }),
        );
        phase("open missing", Box::new(|| assert!(super::Source::open("{0.0.0.00000000}.{00000000-0000-0000-0000-000000000000}").is_err())));
    }
}
