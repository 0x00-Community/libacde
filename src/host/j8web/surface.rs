pub(super) fn frame_waker() -> Box<dyn Fn() + Send> {
    let post = super::tasks::post();
    Box::new(move || _ = post.post(crate::host::webnative::request_frame_now))
}
