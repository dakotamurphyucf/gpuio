use binprot::BinProtWrite;
use gpuio_protocol::{
    NodeId, WindowId, decode,
    row_actions::{Reveal, Role},
    v1::{Message, Op, Transaction, VERSION},
};

#[test]
fn row_action_roles_have_paired_exact_encoding() {
    assert_eq!(VERSION, 10);
    for (role, hex) in [
        (Some(Role::Row(Reveal::Always)), "030001000101820102010000"),
        (
            Some(Role::Row(Reveal::HoverOrFocus)),
            "030001000101820102010001",
        ),
        (Some(Role::Strip), "0300010001018201020101"),
        (None, "03000100010182010200"),
    ] {
        let message = Message::Apply(Transaction {
            window: WindowId::from_parts(0, 1).unwrap(),
            base: 0,
            revision: 1,
            operations: vec![Op::SetRowActions(NodeId::from_parts(1, 2).unwrap(), role)],
        });
        let mut bytes = vec![];
        message.binprot_write(&mut bytes).unwrap();
        assert_eq!(
            bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
            hex,
        );
        assert_eq!(decode(&bytes), Ok(message));
        for end in 0..bytes.len() {
            assert!(decode(&bytes[..end]).is_err());
        }
    }
    let invalid_reveal = [3, 0, 1, 0, 1, 1, 130, 1, 2, 1, 0, 2];
    let invalid_role = [3, 0, 1, 0, 1, 1, 130, 1, 2, 1, 2];
    assert!(decode(&invalid_reveal).is_err());
    assert!(decode(&invalid_role).is_err());
}
