import { useMemo } from "react";
import { View } from "react-native";
import { WebView } from "react-native-webview";
import Svg, { Polyline } from "react-native-svg";
import type { Design } from "@saturn/protocol";

export function DesignSurface({ size, html, strokes }: { size: number; html: string; strokes: Design["strokes"] }) {
  const source = useMemo(() => ({ html }), [html]);
  return (
    <>
      {" "}
      {!!html && (
        <View
          pointerEvents="none"
          accessibilityElementsHidden
          importantForAccessibility="no-hide-descendants"
          style={{
            position: "absolute",
            top: 0,
            left: 0,
            width: 1200,
            height: 800,
            transformOrigin: "top left",
            transform: [{ scale: size / 1200 }],
          }}
        >
          <WebView
            source={source}
            originWhitelist={["*"]}
            onShouldStartLoadWithRequest={(r) => r.url === "about:blank"}
            javaScriptEnabled={false}
            domStorageEnabled={false}
            allowFileAccess={false}
            allowFileAccessFromFileURLs={false}
            allowUniversalAccessFromFileURLs={false}
            mixedContentMode="never"
            incognito
            scrollEnabled={false}
            showsHorizontalScrollIndicator={false}
            showsVerticalScrollIndicator={false}
            textZoom={100}
            setBuiltInZoomControls={false}
            androidLayerType="hardware"
          />
        </View>
      )}
      <Svg width="100%" height="100%" viewBox="0 0 1200 800" pointerEvents="none">
        {strokes.map((s, i) =>
          s.length > 1 ? (
            <Polyline key={i} points={s.join(" ")} fill="none" stroke="#6751e8" strokeWidth={4} strokeLinecap="round" strokeLinejoin="round" />
          ) : null,
        )}
      </Svg>
    </>
  );
}
