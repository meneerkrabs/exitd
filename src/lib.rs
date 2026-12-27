/// Choose the lowest (priority, ID) among eligible jobs. None skips a job.
pub fn next_ready<'a, T>(
    jobs: &'a [T],
    rank: impl Fn(&'a T) -> Option<(u32, &'a str)>,
) -> Option<&'a T> {
    jobs.iter()
        .filter_map(|job| rank(job).map(|key| (key, job)))
        .min_by_key(|(key, _)| *key)
        .map(|(_, job)| job)
}
