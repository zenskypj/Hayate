(() => {
    // Worker realms have no DOM `EventTarget`, so the page XHR shim (which
    // extends it) cannot be reused. This is the same surface reduced to the
    // `on<type>` handlers workers actually use.
    const request = globalThis.fetch;
    const states = { UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 };

    class XMLHttpRequest {
        #method = "GET";
        #url = "";
        #headers = Object.create(null);
        #reply = null;
        #override = "";

        readyState = 0;
        status = 0;
        statusText = "";
        responseText = "";
        response = null;
        responseType = "";
        responseURL = "";
        timeout = 0;
        withCredentials = false;

        constructor() {
            for (const type of [
                "readystatechange", "loadstart", "load", "error", "abort",
                "timeout", "loadend", "progress",
            ]) this["on" + type] = null;
        }

        open(method, url) {
            if (arguments.length < 2) throw new TypeError("open requires a method and URL");
            this.#method = String(method).toUpperCase();
            this.#url = String(url);
            this.#headers = Object.create(null);
            this.#reply = null;
            this.responseText = "";
            this.response = null;
            this.status = 0;
            this.statusText = "";
            if (this.readyState !== states.OPENED) {
                this.readyState = states.OPENED;
                this.#notify("readystatechange");
            }
        }

        overrideMimeType(mime) {
            if (!arguments.length) throw new TypeError("overrideMimeType requires a MIME type");
            if (this.readyState === states.LOADING || this.readyState === states.DONE)
                throw new DOMException("Response is already loading", "InvalidStateError");
            this.#override = String(mime);
        }

        setRequestHeader(name, value) {
            name = String(name).toLowerCase();
            const previous = this.#headers[name];
            this.#headers[name] = previous === undefined
                ? String(value) : previous + ", " + String(value);
        }

        getResponseHeader(name) {
            const value = this.#reply && this.#reply.headers.get(String(name));
            return value === null || value === undefined ? null : value;
        }

        getAllResponseHeaders() {
            let result = "";
            if (this.#reply) this.#reply.headers.forEach((value, name) => {
                result += name + ": " + value + "\r\n";
            });
            return result;
        }

        send(body = null) {
            const init = {
                method: this.#method,
                headers: this.#headers,
                credentials: this.withCredentials ? "include" : "same-origin",
            };
            if (body !== null && this.#method !== "GET" && this.#method !== "HEAD") {
                init.body = body;
            }
            this.#notify("loadstart");
            request(this.#url, init).then(reply => {
                this.#reply = reply;
                this.status = reply.status;
                this.statusText = reply.statusText;
                this.responseURL = reply.url;
                this.readyState = states.HEADERS_RECEIVED;
                this.#notify("readystatechange");
                this.readyState = states.LOADING;
                this.#notify("readystatechange");
                return reply.arrayBuffer();
            }).then(buffer => {
                const type = String(this.responseType);
                const text = type === "arraybuffer" ? "" : xhrDecode(buffer,
                    type === "json" ? "" : this.#override,
                    type === "json" ? "" : this.getResponseHeader("content-type"));
                if (type === "arraybuffer") {
                    this.response = buffer;
                } else if (type === "json") {
                    try { this.response = JSON.parse(text); } catch (_) { this.response = null; }
                } else {
                    this.response = text;
                }
                this.responseText = type === "" || type === "text" ? text : "";
                this.readyState = states.DONE;
                this.#notify("readystatechange");
                this.#notify("load");
                this.#notify("loadend");
            }).catch(() => {
                this.readyState = states.DONE;
                this.status = 0;
                this.#notify("readystatechange");
                this.#notify("error");
                this.#notify("loadend");
            });
        }

        abort() {
            this.readyState = states.DONE;
            this.#notify("readystatechange");
            this.#notify("abort");
            this.#notify("loadend");
        }

        #notify(type) {
            const handler = this["on" + type];
            if (typeof handler === "function") {
                try {
                    handler.call(this, { type, target: this, currentTarget: this });
                } catch (error) {
                    console.log("KAZE_XHR_HANDLER_ERROR", type, error && error.message);
                }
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