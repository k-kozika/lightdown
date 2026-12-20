import { useEffect, useState } from "react";
import {
  Alert,
  Box,
  Button,
  Chip,
  Container,
  CssBaseline,
  Stack,
  ThemeProvider,
  Typography,
} from "@mui/material";
import BoltRounded from "@mui/icons-material/BoltRounded";
import ContentCopyRounded from "@mui/icons-material/ContentCopyRounded";
import ErrorOutlineRounded from "@mui/icons-material/ErrorOutlineRounded";
import { msg } from "./messages";
import type { Session, View } from "./session";
import { SharePanel } from "./SharePanel";
import { ReceivePanel } from "./ReceivePanel";
import { theme } from "./theme";

type Props = { connect: (change: (view: View) => void) => Promise<Session> };
export default function App({ connect }: Props) {
  const [session, setSession] = useState<Session>();
  const [view, setView] = useState<View>();
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");

  function showError(e: unknown) {
    setError(e instanceof Error ? e.message : String(e));
  }

  useEffect(() => {
    let active = true;
    const ready = connect((value) => {
      if (active) setView(value);
    });
    void ready
      .then((s) => {
        if (active) setSession(s);
      })
      .catch(showError);
    const close = () => {
      if (active) {
        active = false;
        void ready.then((s) => s.close()).catch(() => {});
      }
    };
    const restore = (e: PageTransitionEvent) => {
      if (e.persisted) location.reload();
    };
    window.addEventListener("pagehide", close);
    window.addEventListener("pageshow", restore);
    return () => {
      close();
      window.removeEventListener("pagehide", close);
      window.removeEventListener("pageshow", restore);
    };
  }, [connect]);

  function reset() {
    setError("");
    setNotice("");
  }

  async function copyId() {
    if (!view?.id) return;
    reset();
    try {
      await navigator.clipboard.writeText(view.id);
      setNotice(msg.id_copied);
    } catch (e) {
      showError(e);
    }
  }

  const panels = { session, view, reset, showError, showNotice: setNotice };

  return (
    <ThemeProvider theme={theme}>
      <CssBaseline />
      <Container component="main" maxWidth={false} sx={{ maxWidth: 1120, py: { xs: 2, md: 5 } }}>
        <Stack spacing={{ xs: 2, md: 3 }}>
          <Stack component="header" direction="row" spacing={1.5} sx={{ alignItems: "center" }}>
            <Box
              sx={{
                display: "grid",
                placeItems: "center",
                bgcolor: "primary.main",
                color: "white",
                width: 42,
                height: 42,
                borderRadius: "14px",
              }}
            >
              <BoltRounded sx={{ fontSize: 32 }} />
            </Box>
            <Typography variant="h1" sx={{ flex: 1 }}>
              Lightdown
            </Typography>
            {!session && (
              <Chip
                role="status"
                label={error ? msg.start_failed : msg.starting}
                icon={error ? <ErrorOutlineRounded /> : undefined}
                sx={{
                  bgcolor: "action.hover",
                  color: "text.secondary",
                  fontWeight: 650,
                  "& .MuiChip-icon": { color: "inherit", fontSize: 18, ml: 1.3 },
                }}
              />
            )}
          </Stack>

          <Stack
            component="section"
            direction={{ xs: "column", sm: "row" }}
            spacing={2}
            sx={{
              bgcolor: "#e6e9ff",
              color: "#303875",
              borderRadius: 2,
              p: { xs: 2.5, sm: 3 },
              alignItems: { sm: "center" },
            }}
          >
            <Box sx={{ flex: 1, minWidth: 0 }}>
              <Typography variant="body2" sx={{ fontWeight: 700, mb: 0.5 }}>
                {msg.own_id}
              </Typography>
              <Typography
                component="code"
                sx={{
                  fontFamily: "ui-monospace, monospace",
                  fontSize: { xs: 14, md: 17 },
                  userSelect: "all",
                }}
              >
                {view?.id ?? "—"}
              </Typography>
            </Box>
            <Button
              disabled={!view?.id}
              startIcon={<ContentCopyRounded />}
              onClick={() => void copyId()}
              sx={{ bgcolor: "white", color: "primary.main", "&:hover": { bgcolor: "#f6f7ff" } }}
            >
              {msg.copy_id}
            </Button>
          </Stack>

          {error && <Alert severity="error">{error}</Alert>}
          {view?.warning && <Alert severity="warning">{view.warning}</Alert>}
          {notice && (
            <Alert severity="success" role="status">
              {notice}
            </Alert>
          )}

          <Box
            sx={{
              display: "grid",
              gap: { xs: 2, md: 3 },
              gridTemplateColumns: { md: "repeat(2, minmax(0, 1fr))" },
            }}
          >
            <SharePanel {...panels} />
            <ReceivePanel {...panels} />
          </Box>
        </Stack>
      </Container>
    </ThemeProvider>
  );
}
