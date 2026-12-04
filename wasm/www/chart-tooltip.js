// Shared point interaction: visible marks stay small; transparent targets and
// nearest-point selection make overlapping hover areas usable without jitter.
const bindings = new WeakMap();
export function bindChartTooltips(root, { selector = '.chart-hit', tooltipFor, render = (tip, target) => { tip.textContent = target.getAttribute('aria-label'); }, onShow = () => {}, onHide = () => {}, chooseTarget = null }) {
  bindings.get(root)?.();
  let active = null, visible = null, hideTimer;
  const cancelHide = () => { clearTimeout(hideTimer); };
  const hide = () => { cancelHide(); if (visible) visible.hidden = true; active = null; visible = null; onHide(); };
  const leave = () => { cancelHide(); hideTimer = setTimeout(hide, 120); };
  const position = () => {
    if (!active || !visible || visible.hidden) return;
    const bounds = active.getBoundingClientRect();
    if (!bounds.width || bounds.bottom < 0 || bounds.top > innerHeight) { hide(); return; }
    visible.style.left = `${Math.max(8, Math.min(innerWidth - visible.offsetWidth - 8, bounds.left + bounds.width / 2 + 16))}px`;
    visible.style.top = `${Math.max(8, Math.min(innerHeight - visible.offsetHeight - 8, bounds.top + bounds.height / 2 + 16))}px`;
  };
  const show = target => {
    cancelHide();
    if (target === active && visible && !visible.hidden) return;
    if (visible) visible.hidden = true;
    active = target; visible = tooltipFor(target);
    render(visible, target); visible.hidden = false;
    position(); onShow(target);
  };
  const nearest = event => {
    let chosen = null, distance = Infinity;
    for (const target of root.querySelectorAll(selector)) {
      const box = target.getBoundingClientRect(), dx = event.clientX - box.left - box.width / 2, dy = event.clientY - box.top - box.height / 2;
      const squared = dx * dx + dy * dy;
      if (squared <= Math.max(box.width, box.height) ** 2 / 4 && squared < distance) { chosen = target; distance = squared; }
    }
    return chosen;
  };
  const pointer = event => {
    const target = chooseTarget?.(event) || nearest(event) || (!event.clientX && !event.clientY ? event.target.closest?.(selector) : null);
    if (target) show(target); else leave();
  };
  const focus = event => { const target = event.target.closest?.(selector); if (target) show(target); };
  const click = event => { const target = chooseTarget?.(event) || nearest(event) || event.target.closest?.(selector); if (target) show(target); else hide(); };
  const events = [['pointermove', pointer], ['pointerover', pointer], ['pointerleave', leave], ['focusin', focus], ['focusout', leave], ['click', click]];
  for (const [type, handler] of events) root.addEventListener(type, handler);
  window.addEventListener('scroll', position, {capture:true,passive:true});
  const dispose = () => { hide(); window.removeEventListener('scroll', position, true); for (const [type, handler] of events) root.removeEventListener(type, handler); bindings.delete(root); };
  bindings.set(root, dispose);
  return dispose;
}
