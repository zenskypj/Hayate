// Served by wptrunner as /resources/testharnessreport.js.
(function () {
    setup({
        output: %(output)d,
        timeout_multiplier: %(timeout_multiplier)s,
        explicit_timeout: %(explicit_timeout)s,
        debug: %(debug)s
    });
    const url = location.pathname + location.search + location.hash;
    add_completion_callback(function (tests, status) {
        console.log("__KAZE_WPT_RESULT__" + JSON.stringify({
            url: url,
            status: status.status,
            message: status.message,
            stack: status.stack,
            subtests: tests.map(function (test) {
                return {name: test.name, status: test.status, message: test.message, stack: test.stack};
            })
        }));
    });
})();

// The upstream testdriver performs visibility and hit testing first.
// Complete its promise only after the headless page processes the input.
window.addEventListener("DOMContentLoaded", function () {
    if (!window.test_driver_internal) return;
    const pending = new Map();
    let serial = 0;
    window.__hayateFinishClick = function (id) {
        const resolve = pending.get(id);
        pending.delete(id);
        if (resolve) resolve();
    };
    window.test_driver_internal.click = function (element, point) {
        if (element.ownerDocument !== document) return Promise.reject(new Error("Unsupported frame"));
        return new Promise(function (resolve) {
            pending.set(++serial, resolve);
            console.log("__HAYATE_WPT_CLICK__" + JSON.stringify([serial, point.x, point.y, window.scrollX, window.scrollY]));
        });
    };
});
