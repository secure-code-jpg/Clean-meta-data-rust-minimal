use plain_clean::files;
use std::{fs,path::Path,sync::atomic::{AtomicBool,AtomicUsize},time::Instant};
#[test]
fn just_the_preview(){
    let dir=std::env::temp_dir().join(format!("pc-preview-{}",std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path=dir.join("example.pgm");
    fs::write(&path,b"P5\n#Sample camera\n1 1\n255\nX").unwrap();
    let stop=AtomicBool::new(false);
    let (items,_)=files::discover(vec![path],false,&stop,&AtomicUsize::new(0)).unwrap();
    let mut timings=Vec::new();
    for _ in 0..21{
        let start=Instant::now();
        let report=files::preview(&items[0],&stop,Path::new(env!("CARGO_BIN_EXE_plain-clean"))).unwrap();
        timings.push(start.elapsed().as_micros());
        assert!(report.rows.iter().any(|(_,value)|value=="Sample camera"));
    }
    timings.sort_unstable();
    println!("Selected file full isolated preview median {} microseconds. All previews {:?}",timings[10],timings);
    fs::remove_dir_all(&dir).unwrap();
}
