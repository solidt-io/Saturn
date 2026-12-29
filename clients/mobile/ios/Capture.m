// Called only by Saturn's foreground UI. The UI owns all eligibility,
// confirmation and routing. No camera frame or local file path leaves this app.
#import <AVFoundation/AVFoundation.h>
#import <UIKit/UIKit.h>
#import <Speech/Speech.h>
#import <AudioToolbox/AudioToolbox.h>
#include <string.h>

extern void saturn_mobile_event(const uint8_t *bytes, size_t count);

static void sendEvent(NSDictionary *event) {
    NSData *encoded = [NSJSONSerialization dataWithJSONObject:event options:0 error:nil];
    if (encoded) saturn_mobile_event(encoded.bytes, encoded.length);
}

@interface SaturnCapture : NSObject <AVCaptureVideoDataOutputSampleBufferDelegate, AVAudioRecorderDelegate>
@property(atomic,copy) NSString *request;
@property(nonatomic,strong) AVCaptureSession *camera;
@property(atomic,strong) AVCaptureVideoDataOutput *output;
@property(nonatomic,strong) AVAudioRecorder *recorder;
@property(nonatomic,strong) NSTimer *timer;
@property(nonatomic,strong) NSURL *file;
@property(nonatomic) NSTimeInterval lastFrame;
@property(nonatomic) NSTimeInterval spokenAt;
@property(nonatomic) BOOL previousIdle;
@property(nonatomic,strong) SFSpeechRecognizer *recognizer;
@property(nonatomic,strong) SFSpeechRecognitionTask *recognition;
@property(nonatomic) BOOL phoneService;
@end

@implementation SaturnCapture
- (instancetype)init {
    if ((self=[super init])) {
        NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
        [center addObserver:self selector:@selector(interrupt:) name:UIApplicationDidEnterBackgroundNotification object:nil];
        [center addObserver:self selector:@selector(interrupt:) name:AVAudioSessionInterruptionNotification object:nil];
        [center addObserver:self selector:@selector(interrupt:) name:AVCaptureSessionRuntimeErrorNotification object:nil];
        NSFileManager *fm=NSFileManager.defaultManager;
        for (NSURL *file in [fm contentsOfDirectoryAtURL:fm.temporaryDirectory includingPropertiesForKeys:nil options:0 error:nil]) {
            if ([file.lastPathComponent hasPrefix:@"saturn-mic-"] && [file.pathExtension isEqual:@"m4a"]) {
                [fm removeItemAtURL:file error:nil];
            }
        }
    }
    return self;
}
- (void)reset {
    if (!self.request) return;
    self.request=nil;
    [self.recognition cancel];
    self.recognition=nil;
    self.recognizer=nil;
    self.phoneService=NO;
    [self.timer invalidate];
    self.timer=nil;
    UIApplication.sharedApplication.idleTimerDisabled=self.previousIdle;
    if (self.camera) {
        AVCaptureSession *camera=self.camera;
        self.camera=nil;
        self.output=nil;
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{[camera stopRunning];});
    }
    if (self.recorder) {
        self.recorder.delegate=nil;
        [self.recorder stop];
        self.recorder=nil;
    }
    if (self.file) {
        [NSFileManager.defaultManager removeItemAtURL:self.file error:nil];
        self.file=nil;
        [AVAudioSession.sharedInstance setActive:NO withOptions:AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation error:nil];
    }
}
- (void)fail {
    NSString *request=self.request;
    [self reset];
    if (request) sendEvent(@{@"kind":@"captureError",@"id":request});
}

- (void)interrupt:(NSNotification *)event {
    if ([event.name isEqual:AVAudioSessionInterruptionNotification] &&
        [event.userInfo[AVAudioSessionInterruptionTypeKey] unsignedIntegerValue] != AVAudioSessionInterruptionTypeBegan) return;
    dispatch_async(dispatch_get_main_queue(),^{
        if ([event.name isEqual:AVCaptureSessionRuntimeErrorNotification] && event.object!=self.camera) return;
        [self fail];
    });
}

- (void)speechError {
    NSString *request=self.request;
    [self reset];
    if (request) sendEvent(@{@"kind":@"speechError",@"id":request});
}

- (void)recognizeFile {
    NSString *request=self.request;
    SFSpeechURLRecognitionRequest *input=[[SFSpeechURLRecognitionRequest alloc] initWithURL:self.file];
    input.requiresOnDeviceRecognition=!self.phoneService;
    input.shouldReportPartialResults=NO;
    __weak SaturnCapture *weakSelf=self;
    self.recognition=[self.recognizer recognitionTaskWithRequest:input resultHandler:^(SFSpeechRecognitionResult *result,NSError *error) {
        dispatch_async(dispatch_get_main_queue(),^{
            SaturnCapture *capture=weakSelf;
            if (![capture.request isEqual:request]) return;
            if (error) { [capture speechError]; return; }
            if (!result.isFinal) return;
            NSString *text=result.bestTranscription.formattedString;
            [capture reset];
            if (text.length && text.length<=16384) {
                sendEvent(@{@"kind":@"transcript",@"id":request,@"text":text});
            } else {
                sendEvent(@{@"kind":@"silence",@"id":request});
            }
        });
    }];
    if (!self.recognition) [self speechError];
}

- (void)finish {
    if (!self.request || !self.recorder) return;
    [self.timer invalidate];
    self.timer=nil;
    self.recorder.delegate=nil;
    [self.recorder stop];
    self.recorder=nil;
    [AVAudioSession.sharedInstance setActive:NO withOptions:AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation error:nil];
    NSNumber *size=nil;
    [self.file getResourceValue:&size forKey:NSURLFileSizeKey error:nil];
    if (size.unsignedLongLongValue<64 || size.unsignedLongLongValue>1920000) { [self fail]; return; }
    if (self.recognizer) { [self recognizeFile]; return; }
    NSData *bytes = [NSData dataWithContentsOfURL:self.file];
    if (!bytes) { [self fail]; return; }
    NSString *request=self.request;
    [self reset];
    sendEvent(@{@"kind":@"recorded",@"id":request,@"data":[bytes base64EncodedStringWithOptions:0]});
}
- (void)audioRecorderDidFinishRecording:(AVAudioRecorder *)recorder successfully:(BOOL)flag {
    if (recorder!=self.recorder) return;
    if (flag) [self finish]; else [self fail];
}
- (void)audioRecorderEncodeErrorDidOccur:(AVAudioRecorder *)recorder error:(NSError *)error {
    if (recorder==self.recorder) [self fail];
}
- (void)record:(BOOL)handsFree {
    NSString *filename=[NSString stringWithFormat:@"saturn-mic-%@.m4a", NSUUID.UUID.UUIDString];
    self.file=[NSFileManager.defaultManager.temporaryDirectory URLByAppendingPathComponent:filename];
    AVAudioSession *audio=AVAudioSession.sharedInstance;
    if (![audio setCategory:AVAudioSessionCategoryRecord mode:AVAudioSessionModeDefault options:0 error:nil] ||
        ![audio setActive:YES error:nil]) { [self fail]; return; }
    NSDictionary *options=@{AVFormatIDKey:@(kAudioFormatMPEG4AAC), AVSampleRateKey:@16000,
        AVNumberOfChannelsKey:@1, AVEncoderBitRateKey:@32000};
    self.recorder=[[AVAudioRecorder alloc] initWithURL:self.file settings:options error:nil];
    self.recorder.delegate=self;
    self.recorder.meteringEnabled=handsFree;
    self.spokenAt=0;
    if (![self.recorder prepareToRecord] ||
        ![NSFileManager.defaultManager setAttributes:@{NSFileProtectionKey:NSFileProtectionComplete} ofItemAtPath:self.file.path error:nil] ||
        ![self.recorder recordForDuration:60.0]) { [self fail]; return; }
    sendEvent(@{@"kind":@"listening",@"id":self.request});
    __weak SaturnCapture *weakSelf=self;
    self.timer=[NSTimer scheduledTimerWithTimeInterval:0.14 repeats:YES block:^(NSTimer *timer) {
        SaturnCapture *instance=weakSelf;
        AVAudioRecorder *recorder=instance.recorder;
        NSTimeInterval elapsed=recorder.currentTime;
        if (elapsed>=59.0) { [instance finish]; return; }
        if (!handsFree) return;
        [recorder updateMeters];
        if ([recorder peakPowerForChannel:0]>-31.0) instance.spokenAt=elapsed;
        if (instance.spokenAt>0 && elapsed-instance.spokenAt>1.45) {
            [instance finish];
        } else if (instance.spokenAt==0 && elapsed>12) {
            NSString *request=instance.request;
            [instance reset];
            if (request) sendEvent(@{@"kind":@"silence",@"id":request});
        }
    }];
}

- (void)scan {
    AVCaptureDevice *device=[AVCaptureDevice defaultDeviceWithMediaType:AVMediaTypeVideo];
    AVCaptureDeviceInput *input=device ? [AVCaptureDeviceInput deviceInputWithDevice:device error:nil] : nil;
    AVCaptureSession *camera=[[AVCaptureSession alloc] init];
    AVCaptureVideoDataOutput *output=[[AVCaptureVideoDataOutput alloc] init];
    if (!input || ![camera canAddInput:input]) { [self fail]; return; }
    [camera addInput:input];
    if (![camera canAddOutput:output]) { [self fail]; return; }
    [camera addOutput:output];
    if ([camera canSetSessionPreset:AVCaptureSessionPreset1280x720]) camera.sessionPreset=AVCaptureSessionPreset1280x720;
    else if ([camera canSetSessionPreset:AVCaptureSessionPreset640x480]) camera.sessionPreset=AVCaptureSessionPreset640x480;
    else { [self fail]; return; }
    output.videoSettings=@{(__bridge NSString *)kCVPixelBufferPixelFormatTypeKey:@(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange)};
    output.alwaysDiscardsLateVideoFrames=YES;
    AVCaptureConnection *video=[output connectionWithMediaType:AVMediaTypeVideo];
    if (video.isVideoOrientationSupported) video.videoOrientation=AVCaptureVideoOrientationPortrait;
    [output setSampleBufferDelegate:self queue:dispatch_queue_create("dev.saturn.qr",DISPATCH_QUEUE_SERIAL)];
    self.camera=camera;
    self.output=output;
    NSString *request=self.request;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
        if ([self.request isEqual:request]) {
            [camera startRunning];
            if (![self.request isEqual:request]) [camera stopRunning];
        }
    });
}

- (void)captureOutput:(AVCaptureOutput *)output didOutputSampleBuffer:(CMSampleBufferRef)sample fromConnection:(AVCaptureConnection *)connection {
    @autoreleasepool {
        NSString *request=self.request;
        NSTimeInterval now=NSProcessInfo.processInfo.systemUptime;
        if (output!=self.output || !request || now-self.lastFrame<0.33) return;
        self.lastFrame=now;
        CVPixelBufferRef buffer=CMSampleBufferGetImageBuffer(sample);
        if (!buffer || CVPixelBufferGetPlaneCount(buffer)<1 || CVPixelBufferLockBaseAddress(buffer,kCVPixelBufferLock_ReadOnly)!=kCVReturnSuccess) return;
        size_t width=CVPixelBufferGetWidthOfPlane(buffer,0),height=CVPixelBufferGetHeightOfPlane(buffer,0);
        size_t stride=CVPixelBufferGetBytesPerRowOfPlane(buffer,0);
        const uint8_t *source=CVPixelBufferGetBaseAddressOfPlane(buffer,0);
        NSMutableData *luma=nil;
        if (source && width<=1280 && height<=1280 && stride>=width) {
            luma=[NSMutableData dataWithLength:width*height];
            for (size_t y=0;y<height;y++) memcpy((uint8_t *)luma.mutableBytes+y*width,source+y*stride,width);
        }
        CVPixelBufferUnlockBaseAddress(buffer,kCVPixelBufferLock_ReadOnly);
        if (luma && [self.request isEqual:request]) {
            sendEvent(@{@"kind":@"scanFrame",@"id":request,@"width":@(width),@"height":@(height),
                @"data":[luma base64EncodedStringWithOptions:0]});
        }
    }
}

- (void)handle:(NSDictionary *)message {
    NSString *kind=message[@"kind"], *request=message[@"id"];
    if (![request isKindOfClass:NSString.class]) return;
    if ([kind isEqual:@"voiceLanguages"]) {
        NSMutableArray<NSString *> *available=[NSMutableArray array];
        for (NSLocale *locale in SFSpeechRecognizer.supportedLocales) {
            NSString *tag=[locale.localeIdentifier stringByReplacingOccurrencesOfString:@"_" withString:@"-"];
            if (tag.length<=40) [available addObject:tag];
        }
        sendEvent(@{@"kind":@"languages",@"id":request,@"available":available});
        return;
    }
    if ([kind isEqual:@"cancelCapture"] && [request isEqual:self.request]) { [self reset]; return; }
    if ([kind isEqual:@"endRecording"] && [request isEqual:self.request]) { [self finish]; return; }
    BOOL scan=[kind isEqual:@"scan"];
    if (!scan && ![kind isEqual:@"beginRecording"]) return;
    UIApplication *app=UIApplication.sharedApplication;
    if (self.request || app.applicationState!=UIApplicationStateActive) {
        sendEvent(@{@"kind":@"captureError",@"id":request});return;
    }
    self.request=request;
    self.previousIdle=app.idleTimerDisabled;
    app.idleTimerDisabled=YES;
    void (^permission)(BOOL)=^(BOOL granted){
        dispatch_async(dispatch_get_main_queue(),^{
            if (![self.request isEqual:request]) return;
            if (!granted || app.applicationState==UIApplicationStateBackground) { [self fail]; return; }
            if (scan) [self scan]; else [self record:[message[@"handsFree"] boolValue]];
        });
    };
    if (scan) {
        [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:permission];
    } else if ([message[@"device"] boolValue]) {
        [SFSpeechRecognizer requestAuthorization:^(SFSpeechRecognizerAuthorizationStatus status){
            dispatch_async(dispatch_get_main_queue(),^{
                if (![self.request isEqual:request]) return;
                if (status!=SFSpeechRecognizerAuthorizationStatusAuthorized || app.applicationState==UIApplicationStateBackground) {
                    [self speechError];
                    return;
                }
                NSString *language=message[@"language"];
                NSLocale *locale=language.length ? [NSLocale localeWithLocaleIdentifier:language] : NSLocale.currentLocale;
                self.recognizer=[[SFSpeechRecognizer alloc] initWithLocale:locale];
                self.phoneService=[message[@"online"] boolValue];
                if (!self.recognizer || (!self.phoneService && !self.recognizer.supportsOnDeviceRecognition)) {
                    [self speechError];
                    return;
                }
                [AVAudioSession.sharedInstance requestRecordPermission:permission];
            });
        }];
    } else {
        [AVAudioSession.sharedInstance requestRecordPermission:permission];
    }
}
@end

void saturn_capture_command(const uint8_t *bytes,size_t count) {
    @autoreleasepool {
        NSData *data=[NSData dataWithBytes:bytes length:count];
        NSDictionary *message=[NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
        if (![message isKindOfClass:NSDictionary.class]) return;
        dispatch_async(dispatch_get_main_queue(),^{
            static SaturnCapture *capture;
            if (!capture) capture=[[SaturnCapture alloc] init];
            [capture handle:message];
        });
    }
}
