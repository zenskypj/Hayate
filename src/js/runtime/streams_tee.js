// Both ReadableStream.tee and Fetch use this algorithm. Fetch must give
// branch two an independent copy before making the chunk visible to branch one.
function teeStream(reader, ReadableStream, Promise, clone) {
    "use strict";
    const cancelled = [false, false], reasons = [], controllers = [];
    let resolve, reject;
    const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
    const cancellation = { promise, resolve, reject };
    let reading = false, ended = false;
    const fail = error => {
      if (ended) return;
      ended = true;
      for (let i = 0; i < 2; i++) if (!cancelled[i]) controllers[i].error(error);
      cancellation.resolve();
    };
    const pull = () => {
      if (reading || ended) return;
      reading = true;
      return reader.read().then(item => {
        reading = false;
        if (ended) return;
        if (item.done) {
          ended = true;
          for (let i = 0; i < 2; i++) if (!cancelled[i]) controllers[i].close();
          cancellation.resolve();
        } else {
          let copy = item.value;
          if (clone && !cancelled[1]) {
            try { copy = clone(copy); }
            catch (e) { fail(e); reader.cancel(e); return; }
          }
          if (!cancelled[0]) controllers[0].enqueue(item.value);
          if (!cancelled[1]) controllers[1].enqueue(copy);
        }
      }, fail);
    };
    const branches = [];
    for (let i = 0; i < 2; i++) branches[i] = new ReadableStream({
      start(c) { controllers[i] = c; }, pull,
      cancel(reason) {
        cancelled[i] = true; reasons[i] = reason;
        if (cancelled[0] && cancelled[1] && !ended) {
          ended = true;
          reader.cancel(reasons).then(cancellation.resolve, cancellation.reject);
        }
        return cancellation.promise;
      }
    });
    reader.closed.catch(fail);
    return branches;
}
