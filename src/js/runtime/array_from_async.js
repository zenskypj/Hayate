// Private helper. Intrinsics are supplied by the realm, so page bindings and
// replacements of Reflect.apply or Object.defineProperty cannot affect it.
async function fromAsync(C, items, map, receiver, prepare, apply, define, TypeError) {
    "use strict";
    const state = prepare(C, items, map);
    const output = state[0], length = state[1], iterator = state[2];
    const next = state[3], asynchronous = state[4];
    let i = 0;
    while (iterator !== undefined || i < length) {
        let value;
        if (iterator !== undefined) {
            let step = apply(next, iterator, []);
            if (asynchronous) step = await step;
            if (step === null || (typeof step !== "object" && typeof step !== "function"))
                throw new TypeError("iterator result is not an object");
            if (step.done) {
                if (!asynchronous) await step.value;
                break;
            }
            value = step.value;
        } else {
            value = items[i];
        }
        try {
            if (!asynchronous) value = await value;
            if (map !== undefined) value = await apply(map, receiver, [value, i]);
            define(output, i, { __proto__: null, value, writable: true, enumerable: true, configurable: true });
        } catch (error) {
            if (iterator !== undefined) {
                try {
                    const close = iterator.return;
                    if (close != null) {
                        const result = apply(close, iterator, []);
                        if (asynchronous) await result;
                        else await result.value;
                    }
                } catch (ignored) {
                    // The original abrupt completion takes precedence.
                }
            }
            throw error;
        }
        i++;
    }
    output.length = i;
    return output;
}
