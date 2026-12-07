import { createRoot } from 'react-dom/client';
import { App } from './App.tsx';
import './appearance.ts';
import './styles.css';

// Inside the desktop app the window itself is translucent (native vibrancy), so drop the painted backdrop.
if (window.orch?.desktop) document.documentElement.classList.add('desktop');

createRoot(document.getElementById('root')!).render(<App />);
