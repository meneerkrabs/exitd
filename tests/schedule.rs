use exitd::next_ready;
#[test]
fn eligibility_before_priority_then_id() {
    let mut jobs = [
        (0, "disabled", false),
        (3, "slow", true),
        (2, "b", true),
        (2, "a", true),
    ];
    for _ in 0..jobs.len() {
        jobs.rotate_left(1);
        assert_eq!(
            next_ready(&jobs, |j| j.2.then_some((j.0, j.1))),
            Some(&(2, "a", true))
        );
    }
    assert_eq!(next_ready(&jobs, |_| None), None);
    assert_eq!(next_ready::<u8>(&[], |_| None), None);
}
