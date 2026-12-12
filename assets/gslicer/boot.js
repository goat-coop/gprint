const dec = new TextDecoder("utf-8"), enc = new TextEncoder();
const canvas = document.getElementById("viewport-canvas");
const gl = canvas.getContext("webgl2", { antialias: true, alpha: false }) || canvas.getContext("webgl", { antialias: true, alpha: false });
if (!gl) throw new Error("WebGL is not supported by this browser.");

const MESH_VS = "attribute vec3 a_pos;attribute vec3 a_normal;uniform mat4 u_mvp;varying vec3 v_normal;void main(){v_normal=a_normal;gl_Position=u_mvp*vec4(a_pos,1.0);}";
const MESH_FS = "precision mediump float;varying vec3 v_normal;uniform vec3 u_color;uniform float u_alpha;void main(){float nl=length(v_normal);vec3 n=nl>0.0001?v_normal/nl:vec3(0.0,0.0,1.0);vec3 l1=normalize(vec3(0.45,-0.55,0.70));vec3 l2=normalize(vec3(-0.40,0.55,0.35));float s=clamp(0.26+max(dot(n,l1),0.0)*0.68+max(dot(n,l2),0.0)*0.45+max(dot(-n,l1),0.0)*0.20,0.0,1.0);gl_FragColor=vec4(u_color*s,u_alpha);}";
const LINE_VS = "attribute vec3 a_pos;attribute vec3 a_color;uniform mat4 u_mvp;varying vec3 v_color;void main(){v_color=a_color;gl_Position=u_mvp*vec4(a_pos,1.0);}";
const LINE_FS = "precision mediump float;varying vec3 v_color;uniform float u_alpha;void main(){gl_FragColor=vec4(v_color,u_alpha);}";

function mkProg(vsSrc, fsSrc) {
    const sh = (t, s) => { const o = gl.createShader(t); gl.shaderSource(o, s); gl.compileShader(o); return o; };
    const p = gl.createProgram();
    gl.attachShader(p, sh(gl.VERTEX_SHADER, vsSrc));
    gl.attachShader(p, sh(gl.FRAGMENT_SHADER, fsSrc));
    gl.linkProgram(p);
    return p;
}

const meshProg = mkProg(MESH_VS, MESH_FS), lineProg = mkProg(LINE_VS, LINE_FS);
const mLoc = { pos: gl.getAttribLocation(meshProg, "a_pos"), norm: gl.getAttribLocation(meshProg, "a_normal"), mvp: gl.getUniformLocation(meshProg, "u_mvp"), col: gl.getUniformLocation(meshProg, "u_color"), alpha: gl.getUniformLocation(meshProg, "u_alpha") };
const lLoc = { pos: gl.getAttribLocation(lineProg, "a_pos"), col: gl.getAttribLocation(lineProg, "a_color"), mvp: gl.getUniformLocation(lineProg, "u_mvp"), alpha: gl.getUniformLocation(lineProg, "u_alpha") };
const bufs = [gl.createBuffer(), gl.createBuffer(), gl.createBuffer(), gl.createBuffer()];
gl.enable(gl.DEPTH_TEST); gl.depthFunc(gl.LEQUAL); gl.clearColor(0.067, 0.082, 0.114, 1.0);

function syncSize() {
    const dpr = Math.min(window.devicePixelRatio || 1, 2), r = canvas.getBoundingClientRect();
    const w = Math.max(1, Math.floor(r.width * dpr)), h = Math.max(1, Math.floor(r.height * dpr));
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
    gl.viewport(0, 0, canvas.width, canvas.height);
}

const cfg = (typeof window !== "undefined" && window.GSLICER_CONFIG) || {};
const assetBase = (typeof cfg.assetBase === "string" && cfg.assetBase.trim()
    ? cfg.assetBase.trim()
    : new URL(".", import.meta.url).href).replace(/\/+$/, "");
const proxyWsUrl = cfg.proxy === true
    ? `${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/ws`
    : (typeof cfg.proxy === "string" && cfg.proxy.trim() ? cfg.proxy.trim() : null);

let exp = null, ws = null, rafPending = false;
const str = (p, n) => n ? dec.decode(new Uint8Array(exp.memory.buffer, p, n)) : "";
const byId = (p, n) => document.getElementById(str(p, n));
function withBytes(b, fn) {
    const n = b.byteLength, p = n ? exp.gslicer_alloc(n) : 0;
    try { if (n) new Uint8Array(exp.memory.buffer, p, n).set(b); return fn(p, n); }
    finally { if (n) exp.gslicer_dealloc(p, n); }
}
const callStr = (fn, a, b) => {
    const ba = enc.encode(a);
    if (b === undefined) return withBytes(ba, (pa, na) => fn(pa, na));
    const bb = enc.encode(b);
    return withBytes(ba, (pa, na) => withBytes(bb, (pb, nb) => fn(pa, na, pb, nb)));
};

const env = {
    host_dom_set_text: (ip, il, tp, tl) => { const e = byId(ip, il); if (e) e.textContent = str(tp, tl); },
    host_dom_set_html: (ip, il, hp, hl) => { const e = byId(ip, il); if (e) e.innerHTML = str(hp, hl); },
    host_dom_set_value: (ip, il, vp, vl) => { const e = byId(ip, il); if (e) e.value = str(vp, vl); },
    host_dom_set_disabled: (ip, il, d) => { const e = byId(ip, il); if (e) e.disabled = d !== 0; },
    host_dom_set_class: (ip, il, cp, cl, present) => {
        const e = byId(ip, il); if (!e) return;
        const c = str(cp, cl);
        if (present < 0) e.className = c; else e.classList.toggle(c, present !== 0);
    },
    host_dom_set_style: (ip, il, pp, pl, vp, vl) => {
        const e = byId(ip, il); if (!e) return;
        const p = str(pp, pl), v = str(vp, vl);
        if (v) e.style.setProperty(p, v); else e.style.removeProperty(p);
    },
    host_dom_set_attr: (ip, il, ap, al, vp, vl) => { const e = byId(ip, il); if (e) e.setAttribute(str(ap, al), str(vp, vl)); },
    host_dom_get_value: (ip, il, op, oc) => {
        const e = byId(ip, il), b = enc.encode(e ? String(e.value ?? "") : ""), n = Math.min(b.byteLength, oc);
        if (n) new Uint8Array(exp.memory.buffer, op, n).set(b.subarray(0, n));
        return n;
    },
    host_dom_get_checked: (ip, il) => { const e = byId(ip, il); return e && e.checked ? 1 : 0; },
    host_now_ms: () => performance.now(),
    host_request_frame: () => { if (!rafPending) { rafPending = true; requestAnimationFrame(() => { rafPending = false; exp.gslicer_app_frame(); }); } },
    host_set_timeout: (tag, ms) => setTimeout(() => exp.gslicer_app_timeout(tag), Math.max(0, ms)),
    host_download_bytes: (np, nl, dp, dl) => {
        const bytes = new Uint8Array(exp.memory.buffer, dp, dl).slice();
        const a = document.createElement("a");
        a.href = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
        a.download = str(np, nl); document.body.appendChild(a); a.click(); a.remove(); URL.revokeObjectURL(a.href);
    },
    host_has_proxy: () => (proxyWsUrl ? 1 : 0),
    host_ws_connect: () => {
        if (!proxyWsUrl) return;
        if (ws && (ws.readyState === 0 || ws.readyState === 1)) return;
        const sock = new WebSocket(proxyWsUrl);
        sock.binaryType = "arraybuffer"; ws = sock;
        sock.onopen = () => { if (ws === sock) exp.gslicer_app_ws_open(); };
        sock.onclose = () => { if (ws === sock) exp.gslicer_app_ws_close(); };
        sock.onmessage = (ev) => {
            if (ws !== sock) return;
            if (ev.data instanceof ArrayBuffer) withBytes(new Uint8Array(ev.data), (p, n) => exp.gslicer_app_ws_binary(p, n));
            else callStr((p, n) => exp.gslicer_app_ws_text(p, n), String(ev.data));
        };
    },
    host_ws_send_text: (p, n) => { if (!ws || ws.readyState !== 1) return 0; ws.send(str(p, n)); return 1; },
    host_ws_send_binary: (p, n) => { if (!ws || ws.readyState !== 1) return 0; ws.send(new Uint8Array(exp.memory.buffer, p, n).slice().buffer); return 1; },
    host_ws_buffered_amount: () => (ws ? ws.bufferedAmount >>> 0 : 0),
    host_gl_upload_buffer: (slot, dp, fl, dyn) => {
        gl.bindBuffer(gl.ARRAY_BUFFER, bufs[slot]);
        gl.bufferData(gl.ARRAY_BUFFER, fl ? new Float32Array(exp.memory.buffer, dp, fl) : new Float32Array(0), dyn ? gl.DYNAMIC_DRAW : gl.STATIC_DRAW);
    },
    host_gl_append_toolpath: (fp, fl, off, dlen, cap, realloc) => {
        gl.bindBuffer(gl.ARRAY_BUFFER, bufs[3]);
        if (realloc) {
            const tmp = new Float32Array(cap);
            if (fl) tmp.set(new Float32Array(exp.memory.buffer, fp, fl), 0);
            gl.bufferData(gl.ARRAY_BUFFER, tmp, gl.DYNAMIC_DRAW);
        } else if (dlen) {
            gl.bufferSubData(gl.ARRAY_BUFFER, off * 4, new Float32Array(exp.memory.buffer, fp + off * 4, dlen));
        }
    },
    host_gl_canvas_aspect: () => { syncSize(); return canvas.width / Math.max(1, canvas.height); },
    host_gl_render: (mvpPtr, below, showMesh, ghostMesh, bedV, plateV, meshV, tpV) => {
        syncSize(); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
        const mvp = new Float32Array(exp.memory.buffer, mvpPtr, 16).slice();
        const drawMesh = (buf, cnt, col, a, ghost) => {
            gl.useProgram(meshProg); gl.uniformMatrix4fv(mLoc.mvp, false, mvp);
            gl.uniform3f(mLoc.col, col[0], col[1], col[2]); gl.uniform1f(mLoc.alpha, a);
            if (ghost) { gl.enable(gl.BLEND); gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA); gl.depthMask(false); }
            gl.bindBuffer(gl.ARRAY_BUFFER, buf);
            gl.enableVertexAttribArray(mLoc.pos); gl.vertexAttribPointer(mLoc.pos, 3, gl.FLOAT, false, 24, 0);
            gl.enableVertexAttribArray(mLoc.norm); gl.vertexAttribPointer(mLoc.norm, 3, gl.FLOAT, false, 24, 12);
            gl.drawArrays(gl.TRIANGLES, 0, cnt);
            if (ghost) { gl.depthMask(true); gl.disable(gl.BLEND); }
        };
        const drawLines = (buf, cnt, a, blend) => {
            gl.useProgram(lineProg); gl.uniformMatrix4fv(lLoc.mvp, false, mvp); gl.uniform1f(lLoc.alpha, a);
            if (blend) { gl.enable(gl.BLEND); gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA); gl.depthMask(false); }
            gl.bindBuffer(gl.ARRAY_BUFFER, buf);
            gl.enableVertexAttribArray(lLoc.pos); gl.vertexAttribPointer(lLoc.pos, 3, gl.FLOAT, false, 24, 0);
            gl.enableVertexAttribArray(lLoc.col); gl.vertexAttribPointer(lLoc.col, 3, gl.FLOAT, false, 24, 12);
            gl.drawArrays(gl.LINES, 0, cnt);
            if (blend) { gl.depthMask(true); gl.disable(gl.BLEND); }
        };
        if (!below && plateV > 0) drawMesh(bufs[1], plateV, [0.10, 0.125, 0.175], 1.0, false);
        if (bedV > 0) drawLines(bufs[0], bedV, below ? 0.28 : 1.0, Boolean(below));
        if (tpV > 0) drawLines(bufs[3], tpV, 1.0, false);
        if (showMesh && meshV > 0) drawMesh(bufs[2], meshV, [0.30, 0.65, 0.90], ghostMesh ? 0.28 : 1.0, Boolean(ghostMesh));
    },
};

async function start() {
    const wasmUrl = `${assetBase}/gslicer.wasm`;
    let res;
    if (typeof WebAssembly.instantiateStreaming === "function") {
        try { res = await WebAssembly.instantiateStreaming(fetch(wasmUrl), { env }); }
        catch (_) { res = await WebAssembly.instantiate(await (await fetch(wasmUrl)).arrayBuffer(), { env }); }
    } else {
        res = await WebAssembly.instantiate(await (await fetch(wasmUrl)).arrayBuffer(), { env });
    }
    exp = res.instance.exports;

    document.addEventListener("click", (e) => {
        const actBtn = e.target.closest("#printer-list button[data-action]");
        if (actBtn) { e.stopPropagation(); callStr((pa, la, pi, li) => exp.gslicer_app_printer_action(pa, la, pi, li), actBtn.dataset.action, actBtn.dataset.id || ""); return; }
        const card = e.target.closest("#printer-list .printer-card[data-printer-id]");
        if (card) { callStr((pa, la, pi, li) => exp.gslicer_app_printer_action(pa, la, pi, li), "select", card.dataset.printerId || ""); return; }
        const btn = e.target.closest("button[id]");
        if (btn) callStr((p, n) => exp.gslicer_app_click(p, n), btn.id);
    });
    const onField = (e) => { if (e.target?.id) callStr((p, n) => exp.gslicer_app_input(p, n), e.target.id); };
    document.addEventListener("input", onField);
    document.addEventListener("change", async (e) => {
        if (e.target?.id === "stl-input") {
            const f = e.target.files?.[0];
            if (f) { const bytes = new Uint8Array(await f.arrayBuffer()); withBytes(enc.encode(f.name), (np, nl) => withBytes(bytes, (bp, bl) => exp.gslicer_app_load_stl(np, nl, bp, bl))); }
            e.target.value = "";
        } else onField(e);
    });
    document.getElementById("add-printer-form").addEventListener("submit", (e) => { e.preventDefault(); exp.gslicer_app_submit_add_printer(); });

    const wrap = document.getElementById("viewport-wrap"), drop = document.getElementById("drop-overlay");
    let dragDepth = 0;
    wrap.addEventListener("dragenter", (e) => { e.preventDefault(); dragDepth += 1; drop.classList.remove("hidden"); });
    wrap.addEventListener("dragover", (e) => e.preventDefault());
    wrap.addEventListener("dragleave", (e) => { e.preventDefault(); dragDepth = Math.max(0, dragDepth - 1); if (!dragDepth) drop.classList.add("hidden"); });
    wrap.addEventListener("drop", async (e) => {
        e.preventDefault(); dragDepth = 0; drop.classList.add("hidden");
        const files = Array.from(e.dataTransfer?.files || []), f = files.find((x) => x.name.toLowerCase().endsWith(".stl")) || files[0];
        if (f) { const bytes = new Uint8Array(await f.arrayBuffer()); withBytes(enc.encode(f.name), (np, nl) => withBytes(bytes, (bp, bl) => exp.gslicer_app_load_stl(np, nl, bp, bl))); }
    });

    let activePid = null;
    canvas.addEventListener("pointerdown", (e) => { if (activePid !== null) return; activePid = e.pointerId; canvas.setPointerCapture(e.pointerId); exp.gslicer_app_pointer(0, e.clientX, e.clientY, e.button, e.shiftKey ? 1 : 0); });
    canvas.addEventListener("pointermove", (e) => { if (e.pointerId === activePid) exp.gslicer_app_pointer(1, e.clientX, e.clientY, e.button, e.shiftKey ? 1 : 0); });
    const up = (e) => { if (e.pointerId !== activePid) return; if (canvas.hasPointerCapture(e.pointerId)) canvas.releasePointerCapture(e.pointerId); activePid = null; exp.gslicer_app_pointer(2, e.clientX, e.clientY, e.button, 0); };
    canvas.addEventListener("pointerup", up); canvas.addEventListener("pointercancel", up);
    canvas.addEventListener("contextmenu", (e) => e.preventDefault());
    canvas.addEventListener("wheel", (e) => { e.preventDefault(); exp.gslicer_app_pointer(3, 0, e.deltaY, 0, 0); }, { passive: false });
    if (typeof ResizeObserver !== "undefined") new ResizeObserver(() => exp.gslicer_app_resize()).observe(canvas);

    exp.gslicer_app_init();
}

start().catch((err) => {
    const p = document.getElementById("wasm-status"); if (p) { p.textContent = "WASM: Error"; p.className = "pill pill-err"; }
    const t = document.getElementById("toast-bar"); if (t) { t.textContent = `Failed to load WASM: ${err.message}`; t.className = "toast-bar toast-error"; }
});
