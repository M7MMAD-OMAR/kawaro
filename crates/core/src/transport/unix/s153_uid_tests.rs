//! S-153 AC2: the peer user id comparison, unit tested because a real
//! second user cannot be produced on CI. Every unknown id fails closed.

use super::same_user;

#[test]
fn s153_a_peer_with_our_uid_is_served() {
    assert!(same_user(Some(1000), Some(1000)));
}

#[test]
fn s153_a_peer_with_another_uid_is_refused() {
    assert!(!same_user(Some(1001), Some(1000)));
}

#[test]
fn s153_an_unknown_peer_uid_fails_closed() {
    assert!(!same_user(None, Some(1000)));
}

#[test]
fn s153_an_unknown_own_uid_fails_closed() {
    assert!(!same_user(Some(1000), None));
}

#[test]
fn s153_unknown_uids_on_both_sides_fail_closed() {
    assert!(!same_user(None, None));
}
