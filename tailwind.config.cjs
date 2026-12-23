/** @type {import('tailwindcss').Config} */
module.exports = {
  content: ['./index.html', './src/**/*.{ts,tsx}'],
  theme: {
    extend: {
      colors: {
        slate: { 100:'#f3f6f6',200:'#e1e6e6',300:'#c3cbcd',400:'#a2abad',500:'#8e989c',600:'#667074',700:'#383f41',800:'#2a3033',900:'#1c2023' },
        blue: { 100:'#c2f5e5',200:'#a2f0d7',300:'#78e7c4',400:'#59cba7',500:'#39ad90',600:'#16775e',700:'#175c4b' },
        canvas: '#0b0f17',
        panel: '#111827',
        surface: '#161f30',
        borderSubtle: '#1f2937',
      },
    },
  },
  plugins: [],
};
