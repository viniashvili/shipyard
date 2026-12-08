import { createRoot } from 'react-dom/client';
import { App } from './App.tsx';
import { NativeContextMenu } from './ContextMenu.tsx';
import './styles.css';
import { applyCachedAppearance } from './appearance.ts';

// Inside the desktop app the window itself is translucent (native vibrancy), so drop the painted backdrop.
if (window.orch?.desktop) document.documentElement.classList.add('desktop');

// Paint the last saved look before the first render so there is no flash of the default theme.
applyCachedAppearance();

createRoot(document.getElementById('root')!).render(
  <>
    <App />
    <NativeContextMenu />
  </>,
);
