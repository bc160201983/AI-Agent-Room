import React from 'react';
import ReactDOM from 'react-dom/client';
import App from './App';
import './index.css';
import './chat.css';
import './composer.css';
import './markdown.css';
import './workstream.css';
import './features.css';

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);
