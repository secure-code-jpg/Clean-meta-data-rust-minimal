use plain_clean::files;
use std::{fs,sync::atomic::{AtomicBool,AtomicUsize},time::Instant};
#[test]
fn folder_scan(){
    let dir=std::env::temp_dir().join(format!("pc-metrics-{}",std::process::id()));
    fs::create_dir(&dir).unwrap();
    for i in 0..2500 {
        fs::write(dir.join(format!("test-{i}.pgm")),b"P5\n#Sample camera\n1 1\n255\nX").unwrap();
    }
    let mut timings=Vec::new();
    let stop=AtomicBool::new(false);
    for _ in 0..13{
        let start=Instant::now();
        let (items,n)=files::discover(vec![dir.clone()],true,&stop,&AtomicUsize::new(0)).unwrap();
        assert_eq!((items.len(),n),(2500,0));
        timings.push(start.elapsed().as_micros());
    }
    timings.sort_unstable();
    println!("2500 PGM files, median scan {} microseconds. All scans {:?}",timings[6],timings);
    fs::remove_dir_all(&dir).unwrap();
}
