use super::*;

#[test]
fn argv_follows_the_door_grammar() {
    let args = exec_args(Role::Jail, 5, None, "run", &["--ctl-fd".into(), "3".into()]);
    assert_eq!(args, ["v1", "jail", "5", "-", "--", "run", "--ctl-fd", "3"]);
    assert_eq!(
        check_args(Role::Vmm, 7, Some(8)),
        ["v1", "check", "vmm", "7", "8"]
    );
}
