use hayate::js::{Limits, ScriptPage, Value};

fn run(source: &str) -> Vec<String> {
    let mut page = ScriptPage::parse("<!doctype html><body></body>", Limits::default());
    page.evaluate(source).unwrap();
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    page.take_output()
}

#[test]
fn readable_closed_promises_track_close_error_and_release() {
    assert_eq!(
        run(r#"
        let c;
        const stream = new ReadableStream({start(value) { c = value; }});
        const reader = new ReadableStreamDefaultReader(stream);
        const closed = reader.closed;
        closed.then(() => console.log('closed'));
        c.enqueue('last'); c.close();
        reader.read().then(x => console.log(x.value));
        reader.read().then(x => console.log(x.done));
        closed.then(() => {
            reader.releaseLock();
            reader.closed.catch(e => console.log(e.name, stream.locked));
        });
        let e;
        const errorReader = new ReadableStream({start(c) { e = c; }}).getReader();
        errorReader.closed.catch(reason => console.log(reason));
        e.error('broken');
    "#),
        ["closed", "last", "true", "broken", "TypeError false"]
    );
}

#[test]
fn readable_queue_sizes_control_backpressure_and_size_errors_error_the_stream() {
    assert_eq!(
        run(r#"
        let controller;
        const stream = new ReadableStream({start(c) { controller = c; }},
            new ByteLengthQueuingStrategy({highWaterMark: 8}));
        controller.enqueue(new Uint8Array(3));
        controller.enqueue(new Uint8Array(4));
        console.log(controller.desiredSize);
        const reader = stream.getReader();
        reader.read(); console.log(controller.desiredSize);
        let bad;
        const invalid = new ReadableStream({start(c) { bad = c; }}, {size() { return -1; }});
        const closed = invalid.getReader().closed;
        try { bad.enqueue(1); } catch (e) { console.log(e.name); }
        closed.catch(e => console.log(e.name));
    "#),
        ["1", "4", "RangeError", "RangeError"]
    );
}

#[test]
fn writable_stream_serializes_writes_and_waits_for_start() {
    assert_eq!(
        run(r#"
        const start = Promise.withResolvers(), gate = Promise.withResolvers(), events = [];
        const stream = new WritableStream({
            start() { events.push('start'); return start.promise; },
            write(chunk) { events.push(chunk); return chunk === 'a' ? gate.promise : undefined; },
            close() { events.push('close'); }
        });
        const writer = stream.getWriter();
        const a = writer.write('a'), b = writer.write('b'), close = writer.close();
        console.log(events.join(','), stream.locked);
        start.resolve();
        Promise.resolve().then(() => {
            console.log(events.join(',')); gate.resolve();
        });
        Promise.all([a, b, close, writer.closed]).then(() => {
            console.log(events.join(','), writer.desiredSize);
            writer.releaseLock(); console.log(stream.locked);
        });
    "#),
        ["start true", "start,a", "start,a,b,close 0", "false"]
    );
}

#[test]
fn writable_ready_resolves_when_the_weighted_queue_drains() {
    assert_eq!(
        run(r#"
        const gate = Promise.withResolvers();
        const writer = new WritableStream({write() { return gate.promise; }},
            new ByteLengthQueuingStrategy({highWaterMark: 4})).getWriter();
        const write = writer.write(new Uint8Array(6));
        console.log(writer.desiredSize);
        let ready = false;
        writer.ready.then(() => { ready = true; console.log('ready', writer.desiredSize); });
        queueMicrotask(() => { console.log(ready); gate.resolve(); });
        write.then(() => writer.close());
    "#),
        ["-2", "false", "ready 4"]
    );
}

#[test]
fn writable_failure_rejects_pending_work_and_preserves_reason_identity() {
    assert_eq!(
        run(r#"
        const reason = {code: 7};
        let calls = 0;
        const writer = new WritableStream({write() { calls++; throw reason; }}).getWriter();
        const p = [writer.write(1), writer.write(2), writer.close(), writer.closed];
        Promise.all(p.map(x => x.catch(e => e === reason))).then(values => {
            console.log(values.join(','), calls, writer.desiredSize);
        });
    "#),
        ["true,true,true,true 1 null"]
    );
}

#[test]
fn writable_abort_waits_for_the_active_write_and_notifies_the_signal() {
    assert_eq!(
        run(r#"
        let controller;
        const gate = Promise.withResolvers(), events = [];
        const stream = new WritableStream({
            start(c) { controller = c; },
            write() { events.push('write'); return gate.promise; },
            abort(reason) { events.push('abort:' + reason); }
        });
        const writer = stream.getWriter();
        const write = writer.write(1);
        queueMicrotask(() => {
            const aborted = writer.abort('stop');
            console.log(controller.signal.aborted, controller.signal.reason);
            console.log(events.join(',')); gate.resolve();
            Promise.all([write, aborted]).then(() => console.log(events.join(',')));
        });
    "#),
        ["true stop", "write", "write,abort:stop"]
    );
}

#[test]
fn released_writers_cannot_write_or_steal_a_new_lock() {
    assert_eq!(
        run(r#"
        const stream = new WritableStream();
        const first = stream.getWriter(); first.releaseLock();
        const second = new WritableStreamDefaultWriter(stream);
        first.write(1).catch(e => console.log(e.name, stream.locked));
        first.ready.catch(e => console.log(e.name));
        try { first.desiredSize; } catch (e) { console.log(e.name); }
        second.close().then(() => console.log('closed'));
    "#),
        ["TypeError", "TypeError true", "TypeError", "closed"]
    );
}

#[test]
fn transform_pipeline_preserves_order_and_flushes() {
    assert_eq!(
        run(r#"
        const output = [];
        const transform = new TransformStream({
            async transform(chunk, controller) { controller.enqueue(await chunk * 2); },
            flush(controller) { controller.enqueue('end'); }
        });
        ReadableStream.from([1, Promise.resolve(2), 3]).pipeThrough(transform)
            .pipeTo(new WritableStream({write(value) { output.push(value); }}))
            .then(() => console.log(output.join(',')));
    "#),
        ["2,4,6,end"]
    );
}

#[test]
fn transform_does_not_accept_a_write_until_the_readable_side_pulls() {
    assert_eq!(
        run(r#"
        const transform = new TransformStream();
        const writer = transform.writable.getWriter();
        let wrote = false;
        writer.write('x').then(() => { wrote = true; console.log('wrote'); });
        queueMicrotask(() => {
            console.log(wrote);
            const reader = transform.readable.getReader();
            reader.read().then(item => console.log(item.value));
        });
    "#),
        ["false", "x", "wrote"]
    );
}

#[test]
fn transform_failure_reaches_both_sides_of_a_pipe() {
    assert_eq!(
        run(r#"
        const reason = new Error('transform failed');
        let abortReason;
        ReadableStream.from([1]).pipeThrough(new TransformStream({transform() { throw reason; }}))
          .pipeTo(new WritableStream({abort(e) { abortReason = e; }}))
          .catch(e => console.log(e === reason, abortReason === reason));
    "#),
        ["true true"]
    );
}

#[test]
fn pipe_options_and_cancellation_release_both_locks() {
    assert_eq!(
        run(r#"
        const source = ReadableStream.from(['a', 'b']);
        const values = [];
        const destination = new WritableStream({write(x) { values.push(x); }, close() { values.push('close'); }});
        source.pipeTo(destination, {preventClose: true}).then(() => {
            console.log(values.join(','), source.locked, destination.locked);
            return destination.close();
        }).then(() => console.log(values.join(',')));
    "#),
        ["a,b false false", "a,b,close"]
    );
}

#[test]
fn piping_uses_stream_slots_instead_of_overridden_methods() {
    assert_eq!(
        run(r#"
        function overridden() { throw new Error('public method was called'); }
        const source = ReadableStream.from(['kept']);
        const output = [];
        const destination = new WritableStream({write(value) { output.push(value); }});
        source.getReader = overridden;
        destination.getWriter = overridden;
        ReadableStreamDefaultReader.prototype.read = overridden;
        ReadableStreamDefaultReader.prototype.releaseLock = overridden;
        WritableStreamDefaultWriter.prototype.write = overridden;
        WritableStreamDefaultWriter.prototype.releaseLock = overridden;
        source.pipeTo(destination).then(() => {
            console.log(output.join(','), source.locked, destination.locked);
            const next = ReadableStream.from(['through']);
            next.pipeTo = overridden;
            return next.pipeThrough(new TransformStream())
                .pipeTo(new WritableStream({write(value) { output.push(value); }}));
        }).then(() => console.log(output.join(',')))
          .catch(error => console.log(error.message));
    "#),
        ["kept false false", "kept,through"]
    );
}

#[test]
fn pipe_abort_propagates_the_signal_reason_to_source_and_sink() {
    assert_eq!(
        run(r#"
        const signal = new AbortController(), reason = {stop: true}, reasons = [];
        const source = new ReadableStream({cancel(r) { reasons.push(r); }});
        const destination = new WritableStream({abort(r) { reasons.push(r); }});
        source.pipeTo(destination, {signal: signal.signal}).catch(e => {
            console.log(e === reason, reasons.length, reasons.every(x => x === reason), source.locked, destination.locked);
        });
        signal.abort(reason);
    "#),
        ["true 2 true false false"]
    );
}

#[test]
fn readable_async_iteration_can_keep_the_source_open() {
    assert_eq!(
        run(r#"
        const stream = ReadableStream.from([1, 2, 3]);
        const values = stream.values({preventCancel: true});
        values.next().then(item => { console.log(item.value); return values.return('done'); })
            .then(item => { console.log(item.value, item.done, stream.locked); return stream.getReader().read(); })
            .then(item => console.log(item.value));
    "#),
        ["1", "done true false", "2"]
    );
}

#[test]
fn readable_from_cancels_the_iterator_and_rejects_invalid_results() {
    assert_eq!(
        run(r#"
        let returned;
        const input = {
            [Symbol.iterator]() { return this; },
            next() { return {value: Promise.resolve(8), done: false}; },
            return(reason) { returned = reason; return {done: true}; }
        };
        const reader = ReadableStream.from(input).getReader();
        const normal = reader.read().then(item => {
            return reader.cancel('stop').then(() => item.value + ' ' + returned);
        });
        const invalid = ReadableStream.from({[Symbol.iterator]() { return {next() { return 1; }}; }})
            .getReader().read().catch(e => e.name);
        Promise.all([normal, invalid]).then(values => console.log(values.join(' ')));
    "#),
        ["8 stop TypeError"]
    );
}

#[test]
fn readable_tee_delivers_all_chunks_and_combines_cancellation_reasons() {
    assert_eq!(
        run(r#"
        const branches = ReadableStream.from([1, 2, 3]).tee(), output = [[], []];
        Promise.all(branches.map((s, i) => s.pipeTo(new WritableStream({write(x) { output[i].push(x); }}))))
            .then(() => console.log(output[0].join(','), output[1].join(',')));
        const source = new ReadableStream({cancel(reasons) { console.log(reasons.join(',')); }});
        const split = source.tee();
        Promise.all([split[0].cancel('left'), split[1].cancel('right')]).then(() => console.log(source.locked));
    "#),
        ["left,right", "true", "1,2,3 1,2,3"]
    );
}

#[test]
fn encoding_streams_preserve_surrogate_pairs_and_split_multibyte_sequences() {
    assert_eq!(
        run(r#"
        const text = [];
        const unicode = ReadableStream.from(['A\uD83D', '\uDE00', '\uD800']).pipeThrough(new TextEncoderStream())
            .pipeThrough(new TextDecoderStream()).pipeTo(new WritableStream({write(x) { text.push(x); }}))
            .then(() => text.join(''));
        const euro = [];
        const split = ReadableStream.from([new Uint8Array([0xEF, 0xBB]), new Uint8Array([0xBF, 0xE2]),
            new Uint8Array([0x82]), new Uint8Array([0xAC])]).pipeThrough(new TextDecoderStream())
            .pipeTo(new WritableStream({write(x) { euro.push(x); }})).then(() => euro.join(''));
        Promise.all([unicode, split]).then(values => console.log(values.join(' ')));
    "#),
        ["A😀� €"]
    );
}

#[test]
fn fatal_decoder_stream_rejects_truncated_final_input() {
    assert_eq!(
        run(r#"
        const decoder = new TextDecoderStream('utf8', {fatal: true, ignoreBOM: true});
        console.log(decoder.encoding, decoder.fatal, decoder.ignoreBOM);
        ReadableStream.from([new Uint8Array([0xE2])]).pipeThrough(decoder)
            .pipeTo(new WritableStream()).catch(e => console.log(e.name));
    "#),
        ["utf-8 true true", "TypeError"]
    );
}

#[test]
fn stream_interfaces_have_branded_accessors_and_reject_invalid_options() {
    let mut page = ScriptPage::parse("<!doctype html><body></body>", Limits::default());
    assert_eq!(page.evaluate(r#"
        const failures = [];
        for (const action of [
            () => new ReadableStream(null),
            () => new WritableStream(null),
            () => new TransformStream(null),
            () => new WritableStream({}, {highWaterMark: 1n}),
            () => new WritableStream({write: 1}),
            () => new TransformStream({readableType: 'bytes'}),
            () => new WritableStream({}, {highWaterMark: -1}),
            () => new CountQueuingStrategy(),
            () => new WritableStreamDefaultController(),
            () => Object.getOwnPropertyDescriptor(ByteLengthQueuingStrategy.prototype, 'size').get.call({}),
            () => Object.getOwnPropertyDescriptor(ByteLengthQueuingStrategy.prototype, 'highWaterMark').get.call(new CountQueuingStrategy({highWaterMark: 1})),
            () => Object.getOwnPropertyDescriptor(TextDecoderStream.prototype, 'fatal').get.call({})
        ]) { try { action(); failures.push(false); } catch (e) { failures.push(true); } }
        failures.every(Boolean) && Object.prototype.toString.call(new TransformStream()) === '[object TransformStream]'
    "#).unwrap(), Value::Boolean(true));
}

#[test]
fn pipe_closes_an_empty_source_despite_zero_destination_capacity() {
    assert_eq!(
        run(r#"
        const source = new ReadableStream({start(c) { c.close(); }});
        const destination = new WritableStream({close() { console.log('close'); }}, {highWaterMark: 0});
        source.pipeTo(destination).then(() => console.log('finished', source.locked, destination.locked));
    "#),
        ["close", "finished false false"]
    );
}

#[test]
fn pipe_writes_the_final_chunk_before_propagating_close() {
    assert_eq!(
        run(r#"
        const events = [];
        new ReadableStream({start(c) { c.enqueue('last'); c.close(); }})
            .pipeTo(new WritableStream({write(x) { events.push(x); }, close() { events.push('close'); }}))
            .then(() => console.log(events.join(',')));
    "#),
        ["last,close"]
    );
}

#[test]
fn readable_from_closes_a_synchronous_iterator_on_a_rejected_value() {
    assert_eq!(
        run(r#"
        let closed = false;
        const stream = ReadableStream.from({[Symbol.iterator]() { return {
            next() { return {value: Promise.reject('bad'), done: false}; },
            return() { closed = true; return {done: true}; }
        }; }});
        stream.getReader().read().catch(e => console.log(e, closed));
    "#),
        ["bad true"]
    );
}

#[test]
fn readable_from_does_not_read_a_completed_async_iterators_value() {
    assert_eq!(
        run(r#"
        const stream = ReadableStream.from({[Symbol.asyncIterator]() { return {
            next() { return Promise.resolve({done: true, get value() { throw 'unexpected'; }}); }
        }; }});
        stream.getReader().read().then(item => console.log(item.done, item.value));
    "#),
        ["true undefined"]
    );
}

#[test]
fn cancellation_waits_for_callbacks_and_discards_their_return_values() {
    assert_eq!(
        run(r#"
        const input = { [Symbol.iterator]() { return this; }, next() { return {done: false, value: 1}; },
            return() { return {done: true, value: Promise.reject('return failed')}; } };
        const iteratorCancel = ReadableStream.from(input).cancel().catch(e => e);
        const sourceCancel = new ReadableStream({cancel() { return Promise.resolve(42); }}).cancel();
        const sinkAbort = new WritableStream({abort() { return Promise.resolve(42); }}).abort('stop');
        Promise.all([iteratorCancel, sourceCancel, sinkAbort]).then(values => console.log(values[0], values[1], values[2]));
    "#),
        ["return failed undefined undefined"]
    );
}

#[test]
fn tee_errors_queued_branches_as_soon_as_the_source_errors() {
    assert_eq!(
        run(r#"
        let controller;
        const source = new ReadableStream({start(c) { controller = c; c.enqueue('stale'); }});
        const branches = source.tee();
        Promise.resolve().then(() => Promise.resolve()).then(() => {
            controller.error('failed');
            return Promise.resolve();
        }).then(() => Promise.all(branches.map(branch => branch.getReader().read().catch(e => e))))
            .then(errors => console.log(errors.join(','), source.locked));
    "#),
        ["failed,failed true"]
    );
}

#[test]
fn transform_cancel_waits_and_uses_a_rejected_cancellation_reason() {
    assert_eq!(
        run(r#"
        const gate = Promise.withResolvers();
        const transform = new TransformStream({cancel() { return gate.promise; }});
        const writer = transform.writable.getWriter();
        let settled = false;
        const closed = writer.closed.catch(e => { settled = true; return e; });
        const cancelled = transform.readable.cancel('original').catch(e => e);
        queueMicrotask(() => { console.log(settled); gate.reject('cancel failed'); });
        Promise.all([closed, cancelled]).then(reasons => console.log(reasons.join(',')));
    "#),
        ["false", "cancel failed,cancel failed"]
    );
}
