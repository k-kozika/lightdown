#[path = "../../shared/messages/build.rs"]
mod messages;

fn main() {
    messages::compile("../../shared/messages/en.json");
}
