import type { ReactNode } from "react";
import { Box, Paper, Stack, Typography } from "@mui/material";
import type { Session, View } from "./session";

export type PanelProps = {
  session?: Session;
  view?: View;
  reset: () => void;
  showError: (error: unknown) => void;
  showNotice: (text: string) => void;
};

type Props = {
  title: string;
  hint: string;
  icon: ReactNode;
  color: "primary" | "secondary";
  children: ReactNode;
};

export function Panel({ title, hint, icon, color, children }: Props) {
  return (
    <Paper component="section" variant="outlined" sx={panel} aria-label={title}>
      <Stack direction="row" spacing={1.5} sx={{ alignItems: "center" }}>
        <Box
          sx={{
            display: "grid",
            placeItems: "center",
            width: 40,
            height: 40,
            borderRadius: 1.25,
            bgcolor: color === "primary" ? "#edf0ff" : "#e1f6f1",
            color: color + ".main",
          }}
        >
          {icon}
        </Box>
        <Typography variant="h2">{title}</Typography>
      </Stack>
      <Typography variant="body2" color="text.secondary" sx={{ textWrap: "pretty" }}>
        {hint}
      </Typography>
      {children}
    </Paper>
  );
}

const panel = {
  display: "flex",
  flexDirection: "column",
  minWidth: 0,
  gap: 2,
  p: { xs: 2.5, sm: 3.5 },
  borderRadius: 2,
  borderColor: "divider",
};
