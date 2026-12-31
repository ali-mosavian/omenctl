mod curve;
mod fan;
mod ram;
mod rgb;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HELP: &str = "omenctl status
omenctl quiet SECONDS
omenctl fan cpu|rear PERCENT SECONDS  (35–100, 1–30)
omenctl rgb all|front|bar|fan|cpu off|cycle
omenctl rgb all|front|bar|fan|cpu solid|breathe|blink RRGGBB 25|50|75|100
omenctl ram status|off|rainbow|cycle|wave
omenctl ram led INDEX RRGGBB
omenctl ram solid|breathe|chase RRGGBB [more colours, one per LED]
Animations accept --speed 1..5. For another ENE device use ram --bus N --address 0x70 COMMAND.
Use the omen wrapper to load the signed driver temporarily for fan commands.";
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match &args[..] {
        ["quiet", seconds] => curve::run(seconds),
        [] | ["--help"] => {
            println!("{HELP}");
            Ok(())
        }
        ["status"] | ["fan", ..] => fan::run(&args),
        ["ram", args @ ..] => ram::run(args),
        ["rgb", tail @ ..] => rgb::run(tail),
        _ => Err(HELP.into()),
    }
}
