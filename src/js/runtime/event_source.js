;(() => {
  const request = globalThis.fetch;
  class EventSource extends EventTarget {
    #controller = new AbortController();
    #url;
    #credentials;
    #state = 0;
    #retry = 3000;
    #id = "";
    #timer;
    onopen = null;
    onmessage = null;
    onerror = null;

    constructor(url, options = {}) {
      super();
      this.#url = new URL(url, typeof document === "undefined" ? location.href : document.baseURI).href;
      this.#credentials = !!options.withCredentials;
      this.#connect();
    }
    get url() { return this.#url; }
    get withCredentials() { return this.#credentials; }
    get readyState() { return this.#state; }
    close() {
      this.#state = 2;
      clearTimeout(this.#timer);
      this.#controller.abort();
    }
    async #connect() {
      if (this.#state === 2) return;
      try {
        const headers = new Headers({Accept: "text/event-stream"});
        if (this.#id) {
          let bytes = "";
          for (const b of new TextEncoder().encode(this.#id)) bytes += String.fromCharCode(b);
          headers.set("Last-Event-ID", bytes);
        }
        const result = await request(this.#url, {headers, signal: this.#controller.signal,
          credentials: this.#credentials ? "include" : "same-origin"});
        if (this.#state === 2) return;
        const type = (result.headers.get("content-type") || "").split(";")[0].trim().toLowerCase();
        if (result.status !== 200 || type !== "text/event-stream") {
          this.close();
          this.dispatchEvent(new Event("error"));
          return;
        }
        this.#state = 1;
        this.dispatchEvent(new Event("open"));
        const reader = result.body.getReader(), decoder = new TextDecoder();
        const origin = new URL(result.url).origin;
        let buffer = "", data = [], name = "", id = this.#id, cr = false;
        while (this.#state === 1) {
          const part = await reader.read();
          if (part.done) break;
          let text = decoder.decode(part.value, {stream:true});
          if (!text) continue;
          if (cr && text[0] === "\n") text = text.slice(1);
          cr = text.endsWith("\r");
          const lines = (buffer + text).split(/\r\n|[\r\n]/);
          buffer = lines.pop();
          for (const line of lines) {
            if (this.#state !== 1) return;
            if (!line) {
              this.#id = id;
              if (data.length) this.dispatchEvent(new MessageEvent(name || "message",
                {data:data.join("\n"), origin, lastEventId:id}));
              name = "";
              data = [];
              continue;
            }
            const colon = line.indexOf(":");
            const key = colon < 0 ? line : line.slice(0,colon);
            let value = colon < 0 ? "" : line.slice(colon+1);
            if (value[0] === " ") value = value.slice(1);
            if (key === "data") data.push(value);
            if (key === "event") name = value;
            if (key === "id" && !value.includes("\0")) id = value;
            if (key === "retry" && /^[0-9]+$/.test(value)) this.#retry = Math.min(+value,2147483647);
          }
        }
      } catch (error) {
        if (this.#state === 2) return;
      }
      if (this.#state === 2) return;
      this.#state = 0;
      this.dispatchEvent(new Event("error"));
      if (this.#state === 0) this.#timer = setTimeout(() => this.#connect(), this.#retry);
    }
  }
  for (const owner of [EventSource,EventSource.prototype]) {
    for (const [key,value] of Object.entries({CONNECTING:0, OPEN:1, CLOSED:2}))
      Object.defineProperty(owner,key,{value,enumerable:true});
  }
  globalThis.EventSource = EventSource;
})();
