use privilege::Privilege;

fn main() -> std::io::Result<()> {
    let level = Privilege::current()?;
    println!("Process privilege: {level:?}");
    Ok(())
}
