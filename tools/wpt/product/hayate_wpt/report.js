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
