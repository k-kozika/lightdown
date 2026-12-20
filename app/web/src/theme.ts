import { createTheme } from "@mui/material/styles";

export const theme = createTheme({
  palette: {
    primary: { main: "#4855c4" },
    secondary: { main: "#087469" },
    background: { default: "#f5f6fc" },
    text: { primary: "#202643", secondary: "#555e78" },
    divider: "#e0e4f0",
  },
  shape: { borderRadius: 12 },
  typography: {
    fontFamily: 'system-ui, "Noto Sans JP", sans-serif',
    h1: { fontSize: "1.6rem", fontWeight: 740, letterSpacing: "-0.04em" },
    h2: { fontSize: "1.25rem", fontWeight: 700 },
    body2: { lineHeight: 1.7 },
    button: { textTransform: "none", fontWeight: 650, whiteSpace: "nowrap" },
  },
  components: {
    MuiCssBaseline: {
      styleOverrides: {
        "code, bdi": { overflowWrap: "anywhere" },
        "@media (prefers-reduced-motion: reduce)": {
          "*, *::before, *::after": {
            animationDuration: "0.01ms !important",
            transitionDuration: "0.01ms !important",
          },
        },
      },
    },
    MuiStack: { defaultProps: { useFlexGap: true } },
    MuiPaper: {
      defaultProps: { elevation: 0 },
    },
    MuiButton: {
      defaultProps: { disableElevation: true, variant: "contained" },
      styleOverrides: {
        root: {
          minHeight: 44,
          borderRadius: 24,
          paddingInline: 18,
          "&:focus-visible": { outline: "3px solid #818cf8", outlineOffset: 3 },
        },
      },
    },
  },
});

export const list = {
  overflowY: "auto",
  maxHeight: 320,
  bgcolor: "#f7f8fc",
  borderRadius: 1,
  p: 0,
  m: 0,
};
export const item = { minHeight: 44, display: "flex", alignItems: "center", fontSize: "0.9rem" };
