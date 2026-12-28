
#[cfg(test)]
mod hammer {
    use std::time::{Duration, Instant};

    #[test]
    fn hammer() {
        let devices = super::list_devices().unwrap();
        println!("devices {devices:?}");
        let phase = |name: &str, mut work: Box<dyn FnMut()>| {
            let (start, mut count) = (Instant::now(), 0);
            while start.elapsed() < Duration::from_secs(40) {
                work();
                count += 1;
            }
            println!("PHASE {name}: {count} times");
        };
        phase("list", Box::new(|| drop(super::list_devices().unwrap())));
        let mut samples = Vec::new();
        phase(
            "open",
            Box::new(move || {
                for device in &devices {
                    samples.clear();
                    super::Source::open(&device.id).unwrap().read(&mut samples).unwrap();
                }
            }),
        );
        phase("open missing", Box::new(|| assert!(super::Source::open("{0.0.0.00000000}.{00000000-0000-0000-0000-000000000000}").is_err())));
    }
}
