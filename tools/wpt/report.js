add_completion_callback(function(tests, status) {
    console.log("__KAZE_WPT_RESULT__" + JSON.stringify({
        status: status.status,
        message: status.message,
        subtests: tests.map(function(test) {
            return {name: test.name, status: test.status, message: test.message};
        })
    }));
});

window.addEventListener("message", function(event) {
    const data = event.data;
    if (event.origin === location.origin && data && data.kazeWptTest262 === true &&
        typeof window.test262HarnessDone === "function") {
        window.test262HarnessDone(data.status, data.message);
    }
});
