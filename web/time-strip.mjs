// One minute of two-second marks. Omit onPick for a non-interactive rail.
export function drawStrip(target, cells, onPick) {
  if (!target.children.length) {
    for (let i = 0; i < 30; i++) {
      const mark = document.createElement(onPick ? 'button' : 'span');
      mark.className = 'mark';
      if (onPick) {
        mark.onclick = () => onPick(i);
        mark.tabIndex = i === 29 ? 0 : -1;
      }
      mark.append(document.createElement('i'));
      target.append(mark);
    }
    if (onPick) target.onkeydown = moveMark;
  }
  const max = Math.max(1, ...cells.map(cell => cell.rate));
  cells.forEach(({rate, empty, glyph, value}, i) => {
    const mark = target.children[i], bar = mark.firstChild;
    if (onPick) {
      const label = `−${60 - i * 2}s to −${58 - i * 2}s · ${value}`;
      mark.classList.remove('chosen');
      if (mark.title !== label) {
        mark.title = label;
        mark.setAttribute('aria-label', label);
      }
    }
    const tone = glyph === '!' ? 'failure' : glyph === '+' ? 'recovery' : rate ? '' : 'idle';
    if (bar.className !== tone) bar.className = tone;
    const minimum = glyph ? (onPick ? 16 : 12) : 4;
    const height = empty ? '0px' : !rate ? '3px' : `max(${minimum}px, ${100 * rate / max}%)`;
    if (bar.dataset.size !== height) {
      bar.style.height = height;
      bar.dataset.size = height;
    }
    if (bar.textContent !== glyph) bar.textContent = glyph;
  });
}

function moveMark(event) {
  if (!['ArrowRight', 'ArrowLeft'].includes(event.key)) return;
  event.preventDefault();
  const peer = event.key === 'ArrowRight' ? event.target.nextElementSibling : event.target.previousElementSibling;
  if (peer) {
    event.target.tabIndex = -1;
    peer.tabIndex = 0;
    peer.focus();
  }
}
