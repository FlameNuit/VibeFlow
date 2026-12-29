// VibeFlow chat widget.
//
//   <script type="module">
//     import Chatbot from "https://your-server/web.js";
//     Chatbot.init({ chatflowid: "…", apiHost: "https://your-server" });
//   </script>
//
// init() adds a bubble to the page; initFull() fills <vibeflow-fullchatbot>. The chat itself is written in Rust
// (vibeflow-widget_bg.wasm) and is only loaded once.

const server = new URL(".", import.meta.url).href;
const mounted = new Map();
let engine;

const load = () =>
  (engine ??= import(server + "vibeflow-widget.js").then(async (m) => {
    await m.default();
    return m;
  }));

function close(host) {
  mounted.get(host)?.free();
  mounted.delete(host);
  host.shadowRoot?.replaceChildren();
}

async function open(host, props, full) {
  close(host);
  // A second call, or destroy(), cancels a start that is still loading.
  const turn = (host.turn = {});
  try {
    const m = await load();
    if (host.turn !== turn || !host.isConnected) return;
    const root = host.shadowRoot ?? host.attachShadow({ mode: "open" });
    mounted.set(host, m.mount(root, { apiHost: server, ...props }, full));
  } catch (e) {
    console.error("VibeFlow chat widget:", e);
  }
}

const BUBBLE = "vibeflow-chatbot";
// The second name is the one of the pages written for Flowise.
const FULL = "vibeflow-fullchatbot, flowise-fullchatbot";

const Chatbot = {
  /** Bubble at the bottom of the page. A new call replaces the previous bubble. */
  init(props) {
    let host = document.querySelector(BUBBLE);
    if (!host) document.body.append((host = document.createElement(BUBBLE)));
    return open(host, props, false);
  },
  /** Chat in the element `<vibeflow-fullchatbot>`, or in the one whose identifier is `props.id`. */
  initFull(props) {
    let host = props.id ? document.getElementById(props.id) : document.querySelector(FULL);
    if (!host) document.body.append((host = document.createElement("vibeflow-fullchatbot")));
    host.setAttribute("data-full", "");
    // Directly in the page, nothing else gives a height to the chat.
    host.toggleAttribute("data-page", host.parentElement === document.body);
    return open(host, props, true);
  },
  /** Removes the bubble and the full chats. */
  destroy() {
    for (const host of document.querySelectorAll(`${BUBBLE}, ${FULL}, [data-full]`)) {
      host.turn = undefined;
      close(host);
      if (host.localName === BUBBLE) host.remove();
    }
  },
};

globalThis.Chatbot = Chatbot;
export default Chatbot;
export const { init, initFull, destroy } = Chatbot;
