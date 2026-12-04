use binprot::macros::BinProtWrite;

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum Reveal {
    Always,
    HoverOrFocus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum Role {
    Row(Reveal),
    Strip,
}
