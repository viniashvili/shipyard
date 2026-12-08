import { createRoot } from 'react-dom/client';
import { App } from './App.tsx';
import { NativeContextMenu } from './ContextMenu.tsx';
import './styles.css';
import { applyCachedAppearance } from './appearance.ts';

// Inside the macOS desktop app the window itself is translucent (native vibrancy), so drop the painted backdrop.
// Linux windows are opaque, so they keep it.
if (window.orch?.desktop && window.orch.platform !== 'linux') document.documentElement.classList.add('desktop');
// The Linux app is an opaque, natively decorated window: the UI fills it instead of floating inside it.
if (window.orch?.desktop && window.orch.platform === 'linux') document.documentElement.classList.add('linux-app');

// Paint the last saved look before the first render so there is no flash of the default theme.
applyCachedAppearance();

createRoot(document.getElementById('root')!).render(
  <>
    <App />
    <NativeContextMenu />
  </>,
);
