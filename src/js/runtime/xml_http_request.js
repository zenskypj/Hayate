(() => {
    const request = globalThis.fetch;
    const events = ["readystatechange", "loadstart", "progress", "load", "error", "abort", "timeout", "loadend"];
    const states = { UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 };
    const invalidState = () => new DOMException("The request is in an invalid state", "InvalidStateError");

    class XMLHttpRequest extends EventTarget {
        #state = 0;
        #method;
        #url;
        #headers;
        #reply = null;
        #override = "";
        #controller = null;
        #timer = null;
        #result = null;
        #responseType = "";
        #credentials = false;

        timeout = 0;

        constructor() {
            super();
            // `on<type>` IDL handlers are invoked by the event dispatcher
            // itself; registering listeners for them here would fire twice.
            for (const type of events) this["on" + type] = null;
        }

        get readyState() { return this.#state; }
        get status() { return this.#reply ? this.#reply.status : 0; }
        get statusText() { return this.#reply ? this.#reply.statusText : ""; }
        get responseURL() { return this.#reply ? this.#reply.url.split("#")[0] : ""; }
        get responseType() { return this.#responseType; }
        set responseType(value) {
            if (this.#state >= states.LOADING) throw invalidState();
            const type = String(value);
            if (["", "text", "json", "arraybuffer"].includes(type)) this.#responseType = type;
        }

        get withCredentials() { return this.#credentials; }
        set withCredentials(value) {
            if (this.#state > states.OPENED || this.#controller) throw invalidState();
            this.#credentials = Boolean(value);
        }

        get response() {
            return this.#responseType === "" || this.#responseType === "text"
                ? this.responseText : this.#result;
        }

        get responseText() {
            if (this.#responseType !== "" && this.#responseType !== "text") throw invalidState();
            return this.#result === null ? "" : this.#result;
        }

        #loaded = 0;
        #total = 0;
        #notify(type) {
            this.dispatchEvent(type === "readystatechange" ? new Event(type) :
                new ProgressEvent(type, {loaded: this.#loaded, total: this.#total,
                    lengthComputable: this.#total > 0}));
        }

        #progress(controller, loaded) {
            this.#loaded = loaded;
            this.#setState(states.LOADING);
            if (controller !== this.#controller) return false;
            this.#notify("progress");
            return controller === this.#controller;
        }

        #setState(state) {
            this.#state = state;
            this.#notify("readystatechange");
        }

        #stop() {
            if (this.#timer !== null) clearTimeout(this.#timer);
            this.#timer = null;
            const controller = this.#controller;
            this.#controller = null;
            return controller;
        }

        #end(controller, type) {
            if (controller !== this.#controller) return;
            this.#stop();
            if (type !== "load") {
                this.#loaded = this.#total = 0;
                controller.abort();
                this.#reply = null;
                this.#result = null;
            }
            this.#setState(states.DONE);
            if (this.#state !== states.DONE) return;
            this.#notify(type);
            if (this.#state === states.DONE) this.#notify("loadend");
        }

        open(method, url, asynchronous = true) {
            if (arguments.length < 2) throw new TypeError("open requires a method and URL");
            method = String(method);
            if (!/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(method))
                throw new DOMException("Invalid HTTP method", "SyntaxError");
            const upper = method.toUpperCase();
            if (["CONNECT", "TRACE", "TRACK"].includes(upper))
                throw new DOMException("Forbidden HTTP method", "SecurityError");
            if (!asynchronous)
                throw new DOMException("Synchronous requests are unsupported", "NotSupportedError");
            const address = new URL(String(url), typeof document === "undefined" ? location.href : document.baseURI);
            const previous = this.#stop();
            if (previous) previous.abort();
            this.#method = ["DELETE", "GET", "HEAD", "OPTIONS", "POST", "PUT"].includes(upper)
                ? upper : method;
            this.#url = address.href;
            this.#headers = Object.create(null);
            this.#reply = null;
            this.#result = null;
            if (this.#state !== states.OPENED) this.#setState(states.OPENED);
        }

        overrideMimeType(mime) {
            if (!arguments.length) throw new TypeError("overrideMimeType requires a MIME type");
            if (this.readyState === states.LOADING || this.readyState === states.DONE)
                throw new DOMException("Response is already loading", "InvalidStateError");
            this.#override = String(mime);
        }

        setRequestHeader(name, value) {
            if (this.#state !== states.OPENED || this.#controller) throw invalidState();
            name = String(name).toLowerCase();
            value = String(value).replace(/^[\t ]+|[\t ]+$/g, "");
            if (!/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(name) || /[\0\r\n]/.test(value))
                throw new DOMException("Invalid request header", "SyntaxError");
            const previous = this.#headers[name];
            this.#headers[name] = previous === undefined ? value : previous + ", " + value;
        }

        getResponseHeader(name) {
            return this.#reply ? this.#reply.headers.get(name) : null;
        }

        getAllResponseHeaders() {
            let result = "";
            if (this.#reply) this.#reply.headers.forEach((value, name) => {
                result += name + ": " + value + "\r\n";
            });
            return result;
        }

        send(body = null) {
            if (this.#state !== states.OPENED || this.#controller) throw invalidState();
            const controller = this.#controller = new AbortController();
            const options = {
                method: this.#method, headers: this.#headers,
                credentials: this.#credentials ? "include" : "same-origin",
                signal: controller.signal
            };
            if (!["GET", "HEAD"].includes(this.#method) && body !== null) options.body = body;
            this.#loaded = this.#total = 0;
            this.#notify("loadstart");
            if (controller !== this.#controller) return;
            if (this.timeout > 0)
                this.#timer = setTimeout(() => this.#end(controller, "timeout"), this.timeout);
            request(this.#url, options).then(reply => {
                if (controller !== this.#controller) return;
                this.#reply = reply;
                this.#setState(states.HEADERS_RECEIVED);
                if (controller !== this.#controller) return;
                const type = this.#responseType;
                const length = Number(reply.headers.get("content-length"));
                this.#total = Number.isSafeInteger(length) && length > 0 ? length : 0;
                if (type === "" || type === "text") {
                    return xhrReadText(reply, this.#override, (text, loaded) => {
                        if (controller !== this.#controller) return false;
                        this.#result = text;
                        return this.#progress(controller, loaded);
                    }).then(text => {
                        if (controller !== this.#controller) return;
                        this.#result = text;
                        this.#end(controller, "load");
                    });
                }
                return reply.arrayBuffer().then(value => {
                    if (controller !== this.#controller || !this.#progress(controller, value.byteLength)) return;
                    if (type === "json") {
                        try { value = JSON.parse(xhrDecode(value, "", "")); } catch (_) { value = null; }
                    }
                    this.#result = value;
                    this.#end(controller, "load");
                });
            }).catch(() => this.#end(controller, "error"));
        }

        abort() {
            const controller = this.#controller;
            if (controller) this.#end(controller, "abort");
            if (this.#state === states.DONE) {
                this.#state = states.UNSENT;
                this.#reply = null;
                this.#result = null;
            }
        }
    }

    for (const name of Object.keys(states)) {
        const descriptor = { value: states[name], enumerable: true };
        Object.defineProperty(XMLHttpRequest, name, descriptor);
        Object.defineProperty(XMLHttpRequest.prototype, name, descriptor);
    }
    globalThis.XMLHttpRequest = XMLHttpRequest;
})()
